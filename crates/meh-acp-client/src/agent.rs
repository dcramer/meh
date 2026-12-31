use crate::{Client, FromAgent, content::to_acp};
use agent_client_protocol_schema::v2::{
    AgentResponse, BackgroundWork, CancelRequestNotification, CancelSessionNotification,
    CancelTerminalRequest, CancelToolCallRequest, ClientNotification, ClientRequest,
    CloseSessionRequest, IdempotencyKey, PromptRequest, RequestId, SessionConfigOptionValue,
    SetSessionConfigOptionRequest,
};
use meh_acp_extensions::{MoveToBackground, MovedToBackground};
use meh_harness::{Capabilities, GivenBack, LiveAgent, NotSent, Output, Reply, Work, now_ms};
use meh_proto::{content::Block, event::ModelChoice, id::QuestionId};
use std::{
    sync::{Arc, Mutex},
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
}

pub trait Connection: Send + Sync {
    fn deliver(&self, message: ToAgent) -> Work<Result<(), NotSent>>;
}

pub struct AcpAgent<C> {
    connection: C,
    client: Arc<Mutex<Client>>,
    session: String,
    capabilities: Capabilities,
    chosen: tokio::sync::Mutex<ModelChoice>,
}

impl<C: Connection> AcpAgent<C> {
    pub fn new(
        connection: C,
        client: Arc<Mutex<Client>>,
        session: String,
        capabilities: Capabilities,
        choice: ModelChoice,
    ) -> Self {
        Self {
            connection,
            client,
            session,
            capabilities,
            chosen: tokio::sync::Mutex::new(choice),
        }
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

    async fn prompt(&self, handover: &str, content: &[Block]) -> Result<(), NotSent> {
        let content = content.iter().filter_map(to_acp).collect();
        let key = IdempotencyKey::new(handover);
        let key = key.map_err(|error| NotSent::Refused(error.to_string()))?;
        let request = PromptRequest::new(self.session.clone(), content).idempotency_key(key);
        let id = self.client.lock().unwrap().hands_over(handover);
        let request = ToAgent::Request(id, ClientRequest::PromptRequest(Box::new(request)));
        let delivered = self.connection.deliver(request).await;
        if delivered.is_err() {
            self.client.lock().unwrap().was_not_delivered(id);
        }
        delivered
    }

    async fn choose(&self, choice: &ModelChoice) -> Result<(), NotSent> {
        let mut chosen = self.chosen.lock().await;
        let effort = |choice: &ModelChoice| choice.effort.clone();
        let effort = |choice| effort(choice).unwrap_or_else(|| DEFAULT.to_owned());
        let options = [
            (MODEL, chosen.model.clone(), choice.model.clone()),
            (EFFORT, effort(&chosen), effort(choice)),
        ];
        for (option, _, now) in options.into_iter().filter(|(_, before, now)| before != now) {
            let value = SessionConfigOptionValue::Id { value: now.into() };
            let request = SetSessionConfigOptionRequest::new(self.session.clone(), option, value);
            let request = ClientRequest::SetSessionConfigOptionRequest(Box::new(request));
            self.ask(request).await.map_err(NotSent::Refused)?;
        }
        chosen.clone_from(choice);
        Ok(())
    }
}

impl<C: Connection> LiveAgent for AcpAgent<C> {
    fn session(&self) -> String {
        self.session.clone()
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        Box::pin(async move {
            self.choose(choice).await?;
            self.prompt(handover, content).await
        })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(self.prompt(handover, content))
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
            let withdrawn = self.client.lock().unwrap().withdraws(handover);
            let Some((id, given)) = withdrawn else {
                return Ok(GivenBack::Read);
            };
            let cancel = CancelRequestNotification::new(RequestId::Number(id));
            let delivered = self.connection.deliver(ToAgent::Cancel(cancel)).await;
            delivered.map_err(|error| error.to_string())?;
            given.await.map_err(|_| STOPPED.to_owned())
        })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async {
            let cancel = CancelSessionNotification::new(self.session.clone());
            let cancel = ClientNotification::CancelSessionNotification(Box::new(cancel));
            let delivered = self.connection.deliver(ToAgent::Notification(cancel)).await;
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
                _ => return Err("that doesn't run anymore".to_owned()),
            };
            self.ask(request).await.map(drop)
        })
    }

    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async {
            Err(NotSent::Refused(
                "The agent isn't waiting for an answer".to_owned(),
            ))
        })
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        self.client.lock().unwrap().has_unread()
    }

    fn can_rest(&self) -> bool {
        self.client.lock().unwrap().can_rest()
    }
}

pub async fn serve(
    client: Arc<Mutex<Client>>,
    mut stream: mpsc::UnboundedReceiver<FromAgent>,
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
                send(client.lock().unwrap().read(message, now_ms()));
            }
            Some(FromAgent::Flushed(tell)) => {
                let _ = tell.send(());
            }
            Some(FromAgent::Closed(reason)) => {
                error = reason;
                break;
            }
            None => break,
        }
    }
    let mut client = client.lock().unwrap();
    client.closes();
    if client.in_turn() {
        let error = error.unwrap_or_else(|| "The agent stopped unexpectedly".to_owned());
        let _ = outputs.send(Output::CutOff(error));
    }
}
