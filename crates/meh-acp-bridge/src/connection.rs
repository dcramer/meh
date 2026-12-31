use crate::{
    quirks::{Quirks, SpellPrompt, Steering},
    session::{OpenError, Opened, Options, configures, open},
    turns::Turns,
};
use agent_client_protocol_schema::v2::{
    AgentResponse, ClientNotification, ClientRequest, CloseSessionResponse, Error, ErrorCode,
    ExtResponse, PromptRequest, SessionConfigOptionValue, SetSessionConfigOptionRequest,
    SetSessionConfigOptionResponse,
};
use meh_acp::{
    AgentCapabilities, PromptCapabilities, config_options::SessionConfig, protocol as acp,
};
use meh_acp_client::{
    AcpAgent, Client, Connection, DEFAULT, EFFORT, FromAgent, MODEL, Message, ToAgent,
    content::from_acp,
};
use meh_acp_extensions::{JoinsTurn, MetaExtension, MovedToBackground};
use meh_harness::{
    NotSent, Output, Work, new_uuid,
    rpc::{Incoming, Peer, RpcError},
};
use meh_proto::event::ModelChoice;
use serde_json::{Value, json, value::to_raw_value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc},
    task::AbortHandle,
    time::timeout,
};

const CLOSES_WITHIN: Duration = Duration::from_millis(500);

pub trait Host: Send + Sync + 'static {
    fn is_working(&self) -> bool {
        false
    }

    fn end(&self) -> Work<()>;
}

type Stream = mpsc::UnboundedReceiver<FromAgent>;

pub struct Started {
    pub agent: AcpAgent<Bridge>,
    pub outputs: mpsc::UnboundedReceiver<Output>,
    pub peer: Peer,
    pub capabilities: AgentCapabilities,
}

pub async fn start(
    peer: Peer,
    incoming: mpsc::UnboundedReceiver<Incoming>,
    options: Options,
    quirks: Quirks,
    host: impl Host,
) -> Result<Started, OpenError> {
    start_through(peer, incoming, options, quirks, host, |stream| stream).await
}

pub async fn start_through(
    peer: Peer,
    incoming: mpsc::UnboundedReceiver<Incoming>,
    options: Options,
    mut quirks: Quirks,
    host: impl Host,
    relay: impl FnOnce(Stream) -> Stream,
) -> Result<Started, OpenError> {
    let Opened {
        peer,
        session,
        capabilities,
        config,
        incoming,
        unread,
    } = open(peer, incoming, &options, &quirks).await?;
    if quirks.steering == Steering::Extension && !capabilities.steering_supported {
        quirks.steering = Steering::None;
    }
    quirks.capabilities.steer &= quirks.steering != Steering::None;
    let (stream, from_agent) = mpsc::unbounded_channel();
    let agent_capabilities = quirks.capabilities;
    let client = Client::new(session.clone(), &options.folder, Default::default(), true)
        .with_name(quirks.name.clone());
    let shared = Arc::new(Shared {
        peer: peer.clone(),
        session: session.clone(),
        steering: quirks.steering,
        closes_session: quirks.closes_sessions && capabilities.close_session,
        prompt: quirks
            .checks_prompt_capabilities
            .then_some(capabilities.prompt),
        spell_prompt: quirks.spell_prompt.take(),
        host: Box::new(host),
        choice: Mutex::new(options.choice.clone()),
        config: Mutex::new(config),
        choosing: tokio::sync::Mutex::new(()),
        wake: Notify::new(),
        stream: stream.clone(),
        turns: Mutex::new(Turns::new(
            peer.clone(),
            session,
            options.folder,
            quirks,
            stream,
        )),
    });
    let pump = tokio::spawn(pump(shared.clone(), unread, incoming)).abort_handle();
    let bridge = Bridge { shared, pump };
    bridge.shared.choose().await?;
    let (agent, outputs) = AcpAgent::start(
        bridge,
        client,
        relay(from_agent),
        agent_capabilities,
        options.choice,
    );
    Ok(Started {
        agent,
        outputs,
        peer,
        capabilities,
    })
}

pub struct Bridge {
    shared: Arc<Shared>,
    pump: AbortHandle,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

struct Shared {
    peer: Peer,
    session: String,
    steering: Steering,
    closes_session: bool,
    prompt: Option<PromptCapabilities>,
    spell_prompt: Option<SpellPrompt>,
    host: Box<dyn Host>,
    choice: Mutex<ModelChoice>,
    config: Mutex<SessionConfig>,
    choosing: tokio::sync::Mutex<()>,
    wake: Notify,
    stream: mpsc::UnboundedSender<FromAgent>,
    turns: Mutex<Turns>,
}

impl Connection for Bridge {
    fn deliver(&self, message: ToAgent) -> Work<Result<(), NotSent>> {
        let bridge = self.shared.clone();
        Box::pin(async move {
            match message {
                ToAgent::Request(id, ClientRequest::PromptRequest(prompt)) => {
                    bridge.prompt(id, *prompt).await
                }
                ToAgent::Request(id, request) => {
                    let result = Box::new(bridge.answer(request).await);
                    let response = FromAgent::Message(Message::Response { id, result });
                    let _ = bridge.stream.send(response);
                    Ok(())
                }
                ToAgent::Notification(ClientNotification::CancelSessionNotification(_)) => {
                    bridge.turns.lock().unwrap().interrupt()
                }
                ToAgent::Response(id, result) => {
                    let answered = bridge.turns.lock().unwrap().answered(&id, *result);
                    bridge.wake.notify_one();
                    answered
                }
                ToAgent::Notification(_) => Ok(()),
                ToAgent::Cancel(_) => Err(NotSent::Refused(
                    "this agent can't give a message back".to_owned(),
                )),
            }
        })
    }

    fn begins_what_it_holds(&self) -> bool {
        true
    }

    fn keeps_running(&self) -> bool {
        self.shared.turns.lock().unwrap().keeps_running() || self.shared.host.is_working()
    }
}

impl Shared {
    async fn choose(&self) -> Result<(), RpcError> {
        let _choosing = self.choosing.lock().await;
        let choice = self.choice.lock().unwrap().clone();
        let mut config = self.config.lock().unwrap().clone();
        config
            .apply_choice(&self.peer, &self.session, &choice)
            .await?;
        *self.config.lock().unwrap() = config;
        Ok(())
    }

    async fn prompt(&self, id: i64, prompt: PromptRequest) -> Result<(), NotSent> {
        let key = prompt.idempotency_key.map(|key| key.to_string());
        let key = key.unwrap_or_else(new_uuid);
        let mut blocks: Vec<_> = prompt.prompt.iter().filter_map(from_acp).collect();
        if let Some(spell) = &self.spell_prompt {
            blocks = spell(blocks);
        }
        let content = acp::encode_prompt(&blocks, self.prompt.as_ref());
        let content = json!(content.map_err(|error| NotSent::Never(error.to_string()))?);
        let joins = JoinsTurn::from_meta(prompt.meta.as_ref()).is_some();
        match (joins, self.steering) {
            (false, _) => {
                self.turns.lock().unwrap().prepares(true);
                if let Err(error) = self.choose().await {
                    self.turns.lock().unwrap().prepares(false);
                    return Err(match error {
                        RpcError::Unanswered => NotSent::Stopped,
                        error => error.into(),
                    });
                }
                self.turns.lock().unwrap().begins(id, key, content)?;
            }
            (true, Steering::ConcurrentPrompt) => {
                self.turns.lock().unwrap().steers(id, key, content)?;
            }
            (true, Steering::Extension) => self.injects(id, key, content).await?,
            (true, Steering::None) => {
                let why = "this agent takes no messages mid-turn";
                return Err(NotSent::Refused(why.to_owned()));
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    async fn injects(&self, id: i64, key: String, prompt: Value) -> Result<(), NotSent> {
        if !self.turns.lock().unwrap().is_steerable() {
            return Err(NotSent::Stopped);
        }
        let params = json!({"sessionId": self.session, "prompt": prompt});
        let reply = self.peer.request("_session/steering", params).await;
        match reply.as_ref().map(|reply| reply["outcome"].as_str()) {
            Ok(Some("injected")) => {
                self.turns.lock().unwrap().steer_was_injected(id, key);
                Ok(())
            }
            Ok(Some("promptRequired")) => Err(NotSent::Stopped),
            Ok(_) | Err(RpcError::Closed | RpcError::Unanswered) => Err(NotSent::Unsure),
            Err(error) => Err(NotSent::Refused(error.to_string())),
        }
    }

    async fn answer(&self, request: ClientRequest) -> Result<AgentResponse, Error> {
        match request {
            ClientRequest::SetSessionConfigOptionRequest(option) => self.sets(*option),
            ClientRequest::CloseSessionRequest(_) => {
                if self.closes_session {
                    let params = json!({"sessionId": self.session});
                    let closes = self.peer.request("session/close", params);
                    let _ = timeout(CLOSES_WITHIN, closes).await;
                }
                self.host.end().await;
                let done = CloseSessionResponse::new();
                Ok(AgentResponse::CloseSessionResponse(Box::new(done)))
            }
            ClientRequest::ExtMethodRequest(_) => {
                let moved = to_raw_value(&MovedToBackground { has_moved: false });
                let moved = moved.map_err(|_| Error::internal_error())?;
                let moved = ExtResponse::new(Arc::from(moved));
                Ok(AgentResponse::ExtMethodResponse(Box::new(moved)))
            }
            ClientRequest::CancelToolCallRequest(_) | ClientRequest::CancelTerminalRequest(_) => {
                let why = "this agent runs nothing in the background";
                Err(Error::new(ErrorCode::InternalError.into(), why))
            }
            _ => Err(Error::method_not_found()),
        }
    }

    fn sets(&self, option: SetSessionConfigOptionRequest) -> Result<AgentResponse, Error> {
        let SessionConfigOptionValue::Id { value } = option.value else {
            return Err(Error::invalid_params());
        };
        let value = value.0.to_string();
        let mut choice = self.choice.lock().unwrap();
        match &*option.config_id.0 {
            MODEL => choice.model = value,
            EFFORT => choice.effort = Some(value).filter(|value| value != DEFAULT),
            _ => return Err(Error::invalid_params()),
        }
        let done = SetSessionConfigOptionResponse::new(vec![]);
        Ok(AgentResponse::SetSessionConfigOptionResponse(Box::new(
            done,
        )))
    }

    fn handle(&self, message: Incoming) {
        if let Incoming::Notification { method, params } = &message
            && method == "session/update"
            && params["sessionId"] == self.session.as_str()
            && configures(&mut self.config.lock().unwrap(), &params["update"])
        {
            return;
        }
        self.turns.lock().unwrap().handle(message);
    }
}

async fn pump(
    bridge: Arc<Shared>,
    unread: Vec<Incoming>,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
) {
    for message in unread {
        bridge.handle(message);
    }
    loop {
        let deadline = bridge.turns.lock().unwrap().deadline();
        let settles = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            message = incoming.recv() => match message {
                Some(message) => bridge.handle(message),
                None => break,
            },
            () = bridge.wake.notified() => {}
            () = settles => bridge.turns.lock().unwrap().finish_self_started(),
        }
    }
    bridge.turns.lock().unwrap().closes();
}
