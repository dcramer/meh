use meh_acp::{
    AccountContext, AcpAdapter, AgentCapabilities, BridgeError, SIGN_IN_NEEDED, SpawnedAgent,
    SteeringMode,
    bridge::{
        BoxFuture, Closer, map_start_rpc_error, output_to_said, probe_who_via_acp, run_probe,
        send_said, session_who,
    },
};
use meh_acp_bridge::{Bridge, Host, OpenError, Options, Quirks, Started, Steering, start};
use meh_acp_client::AcpAgent;
use meh_harness::{
    LiveAgent, NotSent, Output, Work, adapter_protocol as wire,
    param_allowlist::Rules,
    rpc::{self, INTERNAL, Incoming, NO_METHOD, NOT_FOUND, Peer, RpcError},
};
use meh_proto::event::{EventKind, ModelChoice};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, duplex},
    process::Command,
    sync::{Notify, mpsc},
    task::JoinSet,
};

type HostMessages = mpsc::UnboundedReceiver<Incoming>;
type Result<T, E = BridgeError> = std::result::Result<T, E>;

#[derive(Clone, Default)]
struct Child(Arc<Mutex<Option<Closer>>>);

impl Host for Child {
    fn end(&self) -> Work<()> {
        let closer = self.0.lock().unwrap().take();
        Box::pin(async move {
            if let Some(closer) = closer {
                closer().await;
            }
        })
    }
}

struct Session {
    agent: AcpAgent<Bridge>,
    peer: Peer,
    capabilities: AgentCapabilities,
    account: AccountContext,
    answers_first: tokio::sync::Mutex<()>,
}

async fn run_session(
    adapter: Arc<dyn AcpAdapter>,
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
) {
    let (host, mut messages) = rpc::connect(reader, writer, None);
    let child = Child::default();
    if let Some((session, outputs)) = starts(&adapter, &host, &mut messages, &child).await {
        serve(&adapter, &host, &mut messages, session, outputs).await;
    }
    child.end().await;
}

async fn starts(
    adapter: &Arc<dyn AcpAdapter>,
    host: &Peer,
    messages: &mut HostMessages,
    child: &Child,
) -> Option<(Arc<Session>, mpsc::UnboundedReceiver<Output>)> {
    let asked = loop {
        match messages.recv().await? {
            Incoming::Request { id, method, params } if method == wire::START => {
                break (id, params);
            }
            _ => continue,
        }
    };
    let opened = tokio::select! {
        opened = opens(&**adapter, asked.1, child) => opened,
        () = async { while messages.recv().await.is_some() {} } => return None,
    };
    match opened {
        Ok((started, session, outputs)) => {
            says_it_rests(host, &session.agent);
            let _ = host.respond(asked.0, serde_json::to_value(started).unwrap());
            Some((Arc::new(session), outputs))
        }
        Err(error) => {
            child.end().await;
            let _ = host.fail(asked.0, error.code, error.message);
            None
        }
    }
}

async fn opens(
    adapter: &dyn AcpAdapter,
    params: Value,
    child: &Child,
) -> Result<(wire::Started, Session, mpsc::UnboundedReceiver<Output>)> {
    let start_message: wire::Start = serde_json::from_value(params).unwrap();
    let account = AccountContext::from(&start_message);
    let verifies = adapter.verifies_who_on_session_open();
    let mut who = None;
    if start_message.pays.is_some() && !verifies {
        who = adapter.who(&account).await?;
        if who.is_none() {
            return Err(BridgeError::not_signed_in("not signed in"));
        }
    } else if matches!(start_message.pays, Some(wire::Pays::SignedIn { .. })) {
        who = Some(wire::Who::SignedIn(wire::SignedIn::default()));
    }
    let mut spawned = adapter.spawn_session(&start_message).await?;
    *child.0.lock().unwrap() = spawned.closer.take();
    let (peer, incoming) = rpc::connect(spawned.reader, spawned.writer, adapter.terms_rules());
    let mut quirks = Quirks::new(adapter.name(), adapter.mcp_tool_parser(&start_message));
    let steers = json!({"_meta": {"steering": {"supported": true}}});
    let steers = adapter.steering_mode(&AgentCapabilities::from_initialize(steers));
    quirks.steering = Steering::from(steers);
    quirks.capabilities.steer = true;
    quirks.capabilities.names_threads = adapter.names_threads();
    quirks.approves_tools = adapter.auto_approve_permissions();
    let options = Options {
        folder: start_message.folder.clone(),
        resume: start_message.session.clone(),
        choice: ModelChoice::from(&start_message.choice),
        servers: adapter.mcp_servers(&start_message),
        additional_directories: start_message.skills.clone(),
        auth_method: spawned.auth_method.take(),
        client_version: adapter.client_version().to_owned(),
    };
    let started = start(peer, incoming, options, quirks, child.clone()).await;
    let Started {
        agent,
        outputs,
        peer,
        capabilities,
    } = started.map_err(|error| match error {
        OpenError::Rpc(error) => map_start_rpc_error(adapter.name(), error),
        OpenError::Gone => BridgeError::session_gone(error.to_string()),
        OpenError::NoSession => BridgeError::internal(error.to_string()),
    })?;
    let can = agent.capabilities();
    let started = wire::Started {
        session: agent.session(),
        can: wire::Can {
            steer: can.steer,
            steers_at_once: can.steers_at_once,
            names_threads: can.names_threads,
            says_when_blocked: can.says_when_blocked,
            runs_in_the_background: false,
            moves_to_background: false,
        },
        who,
    };
    let session = Session {
        agent,
        peer,
        capabilities,
        account,
        answers_first: tokio::sync::Mutex::new(()),
    };
    Ok((started, session, outputs))
}

async fn serve(
    adapter: &Arc<dyn AcpAdapter>,
    host: &Peer,
    messages: &mut HostMessages,
    session: Arc<Session>,
    mut outputs: mpsc::UnboundedReceiver<Output>,
) {
    let mut answering = JoinSet::new();
    let names_threads = adapter.names_threads();
    loop {
        tokio::select! {
            output = outputs.recv() => {
                let Some(output) = output else { break };
                let _answered = session.answers_first.lock().await;
                says(host, &session.agent, output, names_threads);
            }
            message = messages.recv() => {
                let Some(message) = message else { break };
                let Incoming::Request { id, method, params } = message else { continue };
                let (adapter, host, session) = (adapter.clone(), host.clone(), session.clone());
                answering.spawn(async move {
                    let answers_first = match method == wire::SAY {
                        true => Some(session.answers_first.lock().await),
                        false => None,
                    };
                    let _ = match answer(&*adapter, &session, &method, params).await {
                        Ok(result) => host.respond(id, result),
                        Err(error) => host.fail(id, error.code, error.message),
                    };
                    drop(answers_first);
                });
            }
        }
    }
    answering.shutdown().await;
    let _ = session.agent.close().await;
}

async fn answer(
    adapter: &dyn AcpAdapter,
    session: &Session,
    method: &str,
    params: Value,
) -> Result<Value> {
    let agent = &session.agent;
    let sent = match method {
        wire::SAY => {
            let say: wire::Say = serde_json::from_value(params).unwrap();
            let choice = ModelChoice::from(&say.choice);
            agent.send(&say.message, &say.content, &choice).await
        }
        wire::STEER if !agent.capabilities().steer => {
            return Err(BridgeError::no_method("steering isn't supported"));
        }
        wire::STEER => {
            let steer: wire::Steer = serde_json::from_value(params).unwrap();
            agent.steer(&steer.message, &steer.content).await
        }
        wire::STOP => {
            let _ = agent.interrupt().await;
            Ok(())
        }
        wire::STOP_TASK => {
            let stopped = agent.stop_task("task").await;
            stopped.map_err(NotSent::Refused)
        }
        wire::GIVE_BACK => return Ok(json!({"given_back": null})),
        wire::WHO => {
            let (account, can) = (&session.account, &session.capabilities);
            let who = session_who(adapter, account, can, &session.peer).await?;
            return Ok(serde_json::to_value(wire::IsIn { who }).unwrap());
        }
        _ => return Err(BridgeError::no_method(format!("no {method}"))),
    };
    sent.map(|()| json!({})).map_err(|error| match error {
        NotSent::Never(why) => BridgeError::never(why),
        NotSent::NotSignedIn => BridgeError::not_signed_in("not signed in"),
        NotSent::Stopped => BridgeError::stopped("no turn is running"),
        NotSent::Unsure => BridgeError::unsure("unsure"),
        NotSent::Refused(why) => BridgeError::internal(why),
    })
}

fn says(host: &Peer, agent: &AcpAgent<Bridge>, output: Output, names_threads: bool) {
    let has_begun = matches!(output, Output::Event(EventKind::TurnStarted));
    let has_ended = matches!(
        output,
        Output::Event(EventKind::TurnFinished { .. }) | Output::TurnFinished { .. }
    );
    let said = match has_begun {
        true => Some(wire::Said::TurnBegan),
        false => output_to_said(output, names_threads),
    };
    if let Some(said) = said {
        send_said(host, &said);
    }
    if has_ended {
        says_it_rests(host, agent);
    }
}

fn says_it_rests(host: &Peer, agent: &AcpAgent<Bridge>) {
    let rests = wire::Said::Rests {
        can: agent.can_rest(),
        may_begin: agent.may_begin_what_it_hasnt_read(),
    };
    send_said(host, &rests);
}

#[path = "../../../meh-acp/src/bridge/spec_tests.rs"]
mod spec_tests;
#[path = "../../../meh-acp/src/bridge/tests.rs"]
mod tests;
