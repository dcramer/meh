use crate::{adapter::Adapter, questions::Reply as ToCodex};
use agent_client_protocol_schema::v2::{
    AgentResponse, CancelTerminalResponse, ClientNotification, ClientRequest, ClientResponse,
    CloseSessionResponse, Error, ErrorCode, PromptRequest, RequestId, SessionConfigOptionValue,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
};
use meh_acp_client::{
    AcpAgent, Client, Connection, DEFAULT, EFFORT, FromAgent, MODEL, Message, ToAgent,
    content::from_acp,
};
use meh_codex::{
    Started,
    session::{self, Opened, Options, Personal, SessionError},
    translator::CAPABILITIES,
};
use meh_harness::{
    LiveEnv, LiveHarness, LiveStart, NotSent, Output, Reply, StartSession, Work,
    background::{LogReader, POLL_INTERVAL},
    models::chosen,
    new_uuid, now_ms,
    process::Process,
    processes::Environment,
    rpc::{Incoming, Peer},
};
use meh_proto::event::ModelChoice;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
    time::MissedTickBehavior,
};

type Stream = mpsc::UnboundedReceiver<FromAgent>;

const STOPPED: &str = "Codex stopped unexpectedly";

#[derive(Default)]
pub struct Live(meh_codex::Live);

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let Started {
                process,
                stdout,
                stdin,
                options,
            } = self.0.start_process(env, spec, environment).await?;
            match start(stdout, stdin, options, Some(process)).await {
                Ok((agent, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(agent),
                    outputs,
                }),
                Err(SessionError::Gone) => Ok(LiveStart::SessionGone),
                Err(error) => Err(error.to_string()),
            }
        })
    }
}

pub async fn start(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    options: Options,
    process: Option<Process>,
) -> Result<(AcpAgent<Codex>, mpsc::UnboundedReceiver<Output>), SessionError> {
    start_through(reader, writer, options, process, |stream| stream).await
}

pub async fn start_through(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    options: Options,
    process: Option<Process>,
    relay: impl FnOnce(Stream) -> Stream,
) -> Result<(AcpAgent<Codex>, mpsc::UnboundedReceiver<Output>), SessionError> {
    let Opened {
        peer,
        incoming,
        thread,
        personal,
    } = session::open(reader, writer, &options).await?;
    let adapter = Adapter::new(&*thread, options.folder.clone(), options.on_plan);
    let adapter = Arc::new(Mutex::new(adapter));
    let (stream, from_agent) = mpsc::unbounded_channel();
    let connection = Codex(Arc::new(Shared {
        peer: peer.clone(),
        process,
        thread: thread.clone(),
        folder: options.folder.clone(),
        personal,
        adapter: adapter.clone(),
        stream: stream.clone(),
        choice: Mutex::new(options.choice.clone()),
        sent_choice: Mutex::new(options.choice.clone()),
    }));
    let client = Client::new(thread, options.folder, Default::default(), true);
    tokio::spawn(pump(peer, incoming, adapter, stream));
    Ok(AcpAgent::start(
        connection,
        client,
        relay(from_agent),
        CAPABILITIES,
        options.choice,
    ))
}

fn send(stream: &mpsc::UnboundedSender<FromAgent>, messages: Vec<Message>) {
    for message in messages {
        let _ = stream.send(FromAgent::Message(message));
    }
}

pub struct Codex(Arc<Shared>);

struct Shared {
    peer: Peer,
    process: Option<Process>,
    thread: String,
    folder: PathBuf,
    personal: Arc<Personal>,
    adapter: Arc<Mutex<Adapter>>,
    stream: mpsc::UnboundedSender<FromAgent>,
    choice: Mutex<ModelChoice>,
    sent_choice: Mutex<ModelChoice>,
}

impl Connection for Codex {
    fn deliver(&self, message: ToAgent) -> Work<Result<(), NotSent>> {
        let codex = self.0.clone();
        Box::pin(async move {
            match message {
                ToAgent::Request(id, ClientRequest::PromptRequest(prompt)) => {
                    codex.prompt(id, *prompt).await
                }
                ToAgent::Request(id, request) => {
                    let result = Box::new(codex.answer(request).await);
                    send(&codex.stream, vec![Message::Response { id, result }]);
                    Ok(())
                }
                ToAgent::Notification(ClientNotification::CancelSessionNotification(cancel)) => {
                    codex.cancel(&cancel.session_id.0).await
                }
                ToAgent::Response(RequestId::Number(id), result) => codex.answered(id, *result),
                ToAgent::Notification(_) | ToAgent::Response(..) => Ok(()),
                ToAgent::Cancel(_) => Err(NotSent::Refused(
                    "Codex can't give a message back".to_owned(),
                )),
            }
        })
    }
}

fn refused(error: impl ToString) -> Error {
    Error::new(ErrorCode::InternalError.into(), error.to_string())
}

impl Shared {
    async fn prompt(&self, id: i64, prompt: PromptRequest) -> Result<(), NotSent> {
        let key = prompt.idempotency_key.map(|key| key.to_string());
        let key = key.unwrap_or_else(new_uuid);
        let blocks: Vec<_> = prompt.prompt.iter().filter_map(from_acp).collect();
        let skills = session::its_skills(&self.peer, &self.folder, &self.personal);
        let input = session::input(&blocks, skills).await;
        let choice = self.choice.lock().unwrap().clone();
        let is_same_choice = *self.sent_choice.lock().unwrap() == choice;
        let mut params = json!({"threadId": self.thread, "input": input,
            "clientUserMessageId": key});
        let method = {
            let mut adapter = self.adapter.lock().unwrap();
            let turn = adapter.state().turn.clone().filter(|_| is_same_choice);
            let method = match &turn {
                Some(turn) => {
                    params["expectedTurnId"] = json!(turn);
                    "turn/steer"
                }
                None => {
                    params["model"] = json!(chosen(&choice.model));
                    params["effort"] = json!(choice.effort);
                    "turn/start"
                }
            };
            adapter.holds(id, &key, turn, prompt.prompt);
            method
        };
        let reply = match self.peer.request(method, params).await {
            Ok(reply) => reply,
            Err(error) => {
                self.adapter.lock().unwrap().didnt_get(&key);
                return Err(SessionError::from(error).into());
            }
        };
        *self.sent_choice.lock().unwrap() = choice;
        if let Some(turn) = reply["turn"]["id"].as_str() {
            let mut adapter = self.adapter.lock().unwrap();
            send(&self.stream, adapter.turn_takes(&key, turn));
        }
        Ok(())
    }

    async fn cancel(&self, session: &str) -> Result<(), NotSent> {
        let turn = {
            let adapter = self.adapter.lock().unwrap();
            let state = adapter.state();
            match session == self.thread {
                true => state.turn.clone(),
                false => state.helpers.get(session).cloned().flatten(),
            }
        };
        let turn = turn.ok_or_else(|| NotSent::Refused(SessionError::NotRunning.to_string()))?;
        let params = json!({"threadId": session, "turnId": turn});
        if session != self.thread {
            self.peer.request("turn/interrupt", params).await?;
            return Ok(());
        }
        {
            let mut adapter = self.adapter.lock().unwrap();
            send(&self.stream, adapter.interrupting());
            reply(&self.peer, adapter.take_replies());
        }
        let result = self.peer.request("turn/interrupt", params).await;
        let mut adapter = self.adapter.lock().unwrap();
        send(&self.stream, adapter.interrupted(&turn, result.is_ok()));
        result?;
        Ok(())
    }

    fn answered(&self, id: i64, result: Result<ClientResponse, Error>) -> Result<(), NotSent> {
        let mut adapter = self.adapter.lock().unwrap();
        let Some(reply) = adapter.answered(id, result) else {
            return Ok(());
        };
        let sent = self.peer.respond(reply.request.clone(), reply.result);
        sent.map_err(|_| {
            adapter.was_not_replied(&reply.request);
            SessionError::NotRunning.into()
        })
    }

    async fn answer(&self, request: ClientRequest) -> Result<AgentResponse, Error> {
        match request {
            ClientRequest::SetSessionConfigOptionRequest(option) => self.choose(*option),
            ClientRequest::CancelTerminalRequest(its) => {
                self.stop_command(&its.terminal_id.0)
                    .await
                    .map_err(refused)?;
                let done = CancelTerminalResponse::new();
                Ok(AgentResponse::CancelTerminalResponse(Box::new(done)))
            }
            ClientRequest::CancelToolCallRequest(its) => {
                self.stop_command(&its.tool_call_id.0)
                    .await
                    .map_err(refused)?;
                let done = agent_client_protocol_schema::v2::CancelToolCallResponse::new();
                Ok(AgentResponse::CancelToolCallResponse(Box::new(done)))
            }
            ClientRequest::CloseSessionRequest(_) => {
                if let Some(process) = &self.process {
                    process.end().await;
                }
                let done = CloseSessionResponse::new();
                Ok(AgentResponse::CloseSessionResponse(Box::new(done)))
            }
            _ => Err(Error::method_not_found()),
        }
    }

    async fn stop_command(&self, id: &str) -> Result<(), SessionError> {
        let command = {
            let adapter = self.adapter.lock().unwrap();
            let command = adapter.state().commands.get(id);
            let command = command.ok_or(SessionError::NotRunning)?;
            let process = command.process.clone();
            process.map(|process| json!({"threadId": command.thread, "processId": process}))
        };
        let command = command.ok_or(SessionError::Unexpected("a command without a process"))?;
        let method = "thread/backgroundTerminals/terminate";
        let answer = self.peer.request(method, command).await?;
        match answer["terminated"] == false {
            true => Err(SessionError::NotRunning),
            false => Ok(()),
        }
    }

    fn choose(&self, option: SetSessionConfigOptionRequest) -> Result<AgentResponse, Error> {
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
}

async fn pump(
    peer: Peer,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    adapter: Arc<Mutex<Adapter>>,
    stream: mpsc::UnboundedSender<FromAgent>,
) {
    let mut logs = LogReader::default();
    let mut looks = tokio::time::interval(POLL_INTERVAL);
    looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let left = adapter.lock().unwrap().left_commands();
        let message = tokio::select! {
            biased;
            message = incoming.recv() => message,
            _ = looks.tick(), if !left.is_empty() => {
                logs.retain(|task| left.iter().any(|(id, ..)| id == task));
                let mut tails = vec![];
                for (id, own, files) in left {
                    let tail = logs.latest(&id, own, &files).await;
                    tails.push((id, tail));
                }
                send(&stream, adapter.lock().unwrap().looks(tails));
                continue;
            }
        };
        match message {
            Some(Incoming::Notification { method, params }) => {
                let mut adapter = adapter.lock().unwrap();
                send(&stream, adapter.notification(&method, &params, now_ms()));
                reply(&peer, adapter.take_replies());
            }
            Some(Incoming::Request { id, method, params }) => {
                let mut adapter = adapter.lock().unwrap();
                let said = match &*method {
                    "mcpServer/elicitation/request" => adapter.asks_a_form(id, &params),
                    "item/tool/requestUserInput" => adapter.asks_the_user(id, &params),
                    _ => {
                        approve(&peer, id, &method, params);
                        continue;
                    }
                };
                send(&stream, said);
                reply(&peer, adapter.take_replies());
            }
            Some(Incoming::Reply { .. }) => {}
            None => break,
        }
    }
    let _ = stream.send(FromAgent::Closed(Some(STOPPED.to_owned())));
}

fn reply(peer: &Peer, replies: Vec<ToCodex>) {
    for ToCodex { request, result } in replies {
        let _ = peer.respond(request, result);
    }
}

fn approve(peer: &Peer, id: Value, method: &str, mut params: Value) {
    let reply = match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            json!({"decision": "accept"})
        }
        "item/permissions/requestApproval" => {
            json!({"permissions": params["permissions"].take(), "scope": "session"})
        }
        _ => {
            let _ = peer.refuse(id, method);
            return;
        }
    };
    let _ = peer.respond(id, reply);
}
