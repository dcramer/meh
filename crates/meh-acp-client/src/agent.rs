use crate::{Client, FromAgent, Message, content::to_acp};
use agent_client_protocol_schema::v2::{
    AgentResponse, BackgroundWork, CancelRequestNotification, CancelSessionNotification,
    CancelTerminalRequest, CancelToolCallRequest, ClientNotification, ClientRequest,
    ClientResponse, CloseSessionRequest, Error, IdempotencyKey, PromptRequest, RequestId,
    SessionConfigOptionValue, SetSessionConfigOptionRequest,
};
use meh_acp_extensions::{JoinsTurn, MetaExtension, MoveToBackground, MovedToBackground};
use meh_harness::{Capabilities, GivenBack, LiveAgent, NotSent, Output, Reply, Work, now_ms};
use meh_proto::{content::Block, event::ModelChoice, id::QuestionId};
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::sync::mpsc;

pub const MODEL: &str = "model";
pub const EFFORT: &str = "effort";
pub const DEFAULT: &str = "default";

const STOPPED: &str = "the agent stopped";

#[derive(Clone, Debug)]
pub enum ToAgent {
    Request(i64, ClientRequest),
    Notification(ClientNotification),
    Cancel(CancelRequestNotification),
    Response(RequestId, Box<Result<ClientResponse, Error>>),
}

pub trait Connection: Send + Sync {
    fn deliver(&self, message: ToAgent) -> Work<Result<(), NotSent>>;

    fn begins_what_it_holds(&self) -> bool {
        false
    }

    fn keeps_running(&self) -> bool {
        false
    }
}

pub struct AcpAgent<C> {
    connection: Arc<C>,
    client: Arc<Mutex<Client>>,
    outputs: mpsc::WeakUnboundedSender<Output>,
    session: String,
    capabilities: Arc<Mutex<Capabilities>>,
    chosen: tokio::sync::Mutex<Chosen>,
}

impl<C: Connection + 'static> AcpAgent<C> {
    pub fn start(
        connection: C,
        client: Client,
        stream: mpsc::UnboundedReceiver<FromAgent>,
        capabilities: Capabilities,
        choice: ModelChoice,
    ) -> (Self, mpsc::UnboundedReceiver<Output>) {
        let session = client.session().to_owned();
        let connection = Arc::new(connection);
        let client = Arc::new(Mutex::new(client));
        let capabilities = Arc::new(Mutex::new(capabilities));
        let (tell, outputs) = mpsc::unbounded_channel();
        let agent = Self {
            connection: connection.clone(),
            client: client.clone(),
            outputs: tell.downgrade(),
            session,
            capabilities: capabilities.clone(),
            chosen: tokio::sync::Mutex::new(Chosen {
                set: choice.clone(),
                taken: choice,
            }),
        };
        let connection = Arc::downgrade(&connection);
        tokio::spawn(serve(client, capabilities, stream, connection, tell));
        (agent, outputs)
    }

    async fn answer(
        &self,
        question: QuestionId,
        text: &str,
        is_dismissed: bool,
    ) -> Result<(), NotSent> {
        let outputs = self.outputs.upgrade();
        let outputs = outputs.ok_or_else(|| NotSent::Refused(STOPPED.to_owned()))?;
        let replies = {
            let mut client = self.client.lock().unwrap();
            for output in client.answer(question, text, is_dismissed)? {
                let _ = outputs.send(output);
            }
            client.take_replies()
        };
        for (id, response) in replies {
            let reply = ToAgent::Response(id.clone(), Box::new(response));
            if let Err(error) = self.connection.deliver(reply).await {
                let mut client = self.client.lock().unwrap();
                for output in client.reply_was_not_delivered(&id) {
                    let _ = outputs.send(output);
                }
                return Err(error);
            }
        }
        Ok(())
    }

    async fn ask(&self, request: ClientRequest) -> Result<AgentResponse, String> {
        let (id, answer) = self.client.lock().unwrap().asks();
        let delivered = self.connection.deliver(ToAgent::Request(id, request)).await;
        if let Err(error) = delivered {
            self.client.lock().unwrap().was_not_delivered(id);
            return Err(error.to_string());
        }
        let answer = answer.await.map_err(|_| STOPPED.to_owned())?;
        answer.map_err(|error| error.message)
    }

    async fn prompt(
        &self,
        handover: &str,
        content: &[Block],
        choice: Option<&ModelChoice>,
    ) -> Result<(), NotSent> {
        let content = content.iter().filter_map(to_acp).collect();
        let key = IdempotencyKey::new(handover);
        let key = key.map_err(|error| NotSent::Refused(error.to_string()))?;
        let joins = choice.is_none().then(|| JoinsTurn {}.to_meta());
        let request = PromptRequest::new(self.session.clone(), content)
            .idempotency_key(key)
            .meta(joins);
        let mut waits = Undelivered {
            client: &self.client,
            id: Some(self.client.lock().unwrap().hands_over(handover)),
        };
        let mut chosen = self.chosen.lock().await;
        let choice = choice.unwrap_or(&chosen.taken).clone();
        self.choose(&mut chosen.set, &choice).await?;
        let Some(id) = waits.leaves() else {
            return Err(NotSent::Refused("it was taken back".to_owned()));
        };
        let request = ToAgent::Request(id, ClientRequest::PromptRequest(Box::new(request)));
        let delivered = self.connection.deliver(request).await;
        match delivered {
            Ok(()) => chosen.taken = choice,
            Err(_) => self.client.lock().unwrap().was_not_delivered(id),
        }
        delivered
    }

    async fn choose(&self, set: &mut ModelChoice, choice: &ModelChoice) -> Result<(), NotSent> {
        if set.model != choice.model {
            self.set_option(MODEL, choice.model.clone()).await?;
            set.model.clone_from(&choice.model);
        }
        if set.effort != choice.effort {
            let effort = choice.effort.clone();
            let effort = effort.unwrap_or_else(|| DEFAULT.to_owned());
            self.set_option(EFFORT, effort).await?;
            set.effort.clone_from(&choice.effort);
        }
        Ok(())
    }

    async fn set_option(&self, option: &'static str, value: String) -> Result<(), NotSent> {
        let value = SessionConfigOptionValue::Id {
            value: value.into(),
        };
        let request = SetSessionConfigOptionRequest::new(self.session.clone(), option, value);
        let request = ClientRequest::SetSessionConfigOptionRequest(Box::new(request));
        self.ask(request).await.map(drop).map_err(NotSent::Refused)
    }
}

struct Chosen {
    set: ModelChoice,
    taken: ModelChoice,
}

struct Undelivered<'a> {
    client: &'a Mutex<Client>,
    id: Option<i64>,
}

impl Undelivered<'_> {
    fn leaves(&mut self) -> Option<i64> {
        let is_wanted = |id: &i64| !self.client.lock().unwrap().is_withdrawn(*id);
        self.id.take_if(|id| is_wanted(id))
    }
}

impl Drop for Undelivered<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.client.lock().unwrap().was_not_delivered(id);
        }
    }
}

impl<C: Connection + 'static> LiveAgent for AcpAgent<C> {
    fn session(&self) -> String {
        self.session.clone()
    }

    fn capabilities(&self) -> Capabilities {
        *self.capabilities.lock().unwrap()
    }

    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        Box::pin(self.prompt(handover, content, Some(choice)))
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(self.prompt(handover, content, None))
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        Box::pin(async {
            let session_id = self.session.clone();
            let request = MoveToBackground { session_id }.to_request();
            let answer = self
                .ask(request.map_err(|error| error.to_string())?)
                .await?;
            let AgentResponse::ExtMethodResponse(answer) = answer else {
                return Ok(false);
            };
            let moved = serde_json::from_str::<MovedToBackground>(answer.0.get());
            Ok(moved.is_ok_and(|moved| moved.has_moved))
        })
    }

    fn give_back<'a>(&'a self, handover: &'a str) -> Reply<'a, GivenBack> {
        Box::pin(async move {
            let (withdrawn, is_closed) = {
                let mut client = self.client.lock().unwrap();
                (client.withdraws(handover), client.is_closed())
            };
            let Some((id, mut given)) = withdrawn else {
                return match is_closed {
                    true => Err(STOPPED.to_owned()),
                    false => Ok(GivenBack::Read),
                };
            };
            let cancel = CancelRequestNotification::new(RequestId::Number(id));
            let delivered = self.connection.deliver(ToAgent::Cancel(cancel)).await;
            if let Err(error) = delivered {
                self.client.lock().unwrap().stays(id);
                return given.try_recv().map_err(|_| error.to_string());
            }
            given.await.map_err(|_| STOPPED.to_owned())
        })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async {
            let cancel = CancelSessionNotification::new(self.session.clone());
            let cancel = ClientNotification::CancelSessionNotification(Box::new(cancel));
            self.client.lock().unwrap().interrupting();
            let delivered = self.connection.deliver(ToAgent::Notification(cancel)).await;
            if let Some(outputs) = self.outputs.upgrade() {
                let mut client = self.client.lock().unwrap();
                for output in client.was_interrupted(delivered.is_ok()) {
                    let _ = outputs.send(output);
                }
                reply(&Arc::downgrade(&self.connection), client.take_replies());
            }
            delivered.map_err(|error| error.to_string())
        })
    }

    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async {
            let request = CloseSessionRequest::new(self.session.clone());
            let request = ClientRequest::CloseSessionRequest(Box::new(request));
            self.ask(request).await.map(drop)
        })
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        Box::pin(async move {
            let item = self.client.lock().unwrap().work(task).cloned();
            let session = self.session.clone();
            let request = match item {
                Some(BackgroundWork::Subagent(child)) => {
                    let cancel = CancelSessionNotification::new(child.session_id);
                    let cancel = ClientNotification::CancelSessionNotification(Box::new(cancel));
                    let delivered = self.connection.deliver(ToAgent::Notification(cancel)).await;
                    return delivered.map_err(|error| error.to_string());
                }
                Some(BackgroundWork::Terminal(its)) => {
                    let request = CancelTerminalRequest::new(session, its.terminal_id);
                    ClientRequest::CancelTerminalRequest(Box::new(request))
                }
                Some(BackgroundWork::ToolCall(its)) => {
                    let request = CancelToolCallRequest::new(session, its.tool_call_id);
                    ClientRequest::CancelToolCallRequest(Box::new(request))
                }
                _ => {
                    let request = CancelToolCallRequest::new(session, task.to_owned());
                    ClientRequest::CancelToolCallRequest(Box::new(request))
                }
            };
            self.ask(request).await.map(drop)
        })
    }

    fn answer<'a>(&'a self, question: QuestionId, text: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(self.answer(question, text, false))
    }

    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(self.answer(question, note, true))
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        self.connection.begins_what_it_holds() && self.client.lock().unwrap().has_unread()
    }

    fn can_rest(&self) -> bool {
        self.client.lock().unwrap().can_rest() && !self.connection.keeps_running()
    }
}

fn reply<C: Connection + 'static>(
    connection: &Weak<C>,
    replies: Vec<(RequestId, Result<ClientResponse, Error>)>,
) {
    for (id, response) in replies {
        let Some(connection) = connection.upgrade() else {
            return;
        };
        let response = ToAgent::Response(id, Box::new(response));
        tokio::spawn(connection.deliver(response));
    }
}

async fn serve<C: Connection + 'static>(
    client: Arc<Mutex<Client>>,
    capabilities: Arc<Mutex<Capabilities>>,
    mut stream: mpsc::UnboundedReceiver<FromAgent>,
    connection: Weak<C>,
    outputs: mpsc::UnboundedSender<Output>,
) {
    let send = |all: Vec<Output>| {
        for output in all {
            let _ = outputs.send(output);
        }
    };
    let mut error = None;
    loop {
        let due = client.lock().unwrap().deadline();
        let due_in = due.map(|at| Duration::from_millis(at.saturating_sub(now_ms())));
        let news = tokio::select! {
            biased;
            news = stream.recv() => news,
            () = tokio::time::sleep(due_in.unwrap_or_default()), if due_in.is_some() => {
                send(client.lock().unwrap().tick(now_ms()));
                continue;
            }
        };
        match news {
            Some(FromAgent::Message(message)) => {
                let mut client = client.lock().unwrap();
                send(client.read(message, now_ms()));
                reply(&connection, client.take_replies());
            }
            Some(FromAgent::Flushed(tell)) => {
                let _ = tell.send(());
            }
            Some(FromAgent::Capabilities(news)) => {
                *capabilities.lock().unwrap() = news;
                send(vec![Output::Capabilities(news)]);
            }
            Some(FromAgent::Closed(reason)) => {
                error = reason;
                break;
            }
            None => break,
        }
    }
    let was_in_turn = {
        let mut client = client.lock().unwrap();
        send(client.closes());
        client.in_turn()
    };
    if was_in_turn {
        let error = error.unwrap_or_else(|| "The agent stopped unexpectedly".to_owned());
        let _ = outputs.send(Output::CutOff(error));
    }
    drop(outputs);
    while let Some(late) = stream.recv().await {
        if let FromAgent::Message(message @ Message::Response { .. }) = late {
            client.lock().unwrap().read(message, now_ms());
        }
    }
}
