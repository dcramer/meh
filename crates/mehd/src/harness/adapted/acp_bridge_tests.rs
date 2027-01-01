use super::{
    probe::Probe,
    protocol as wire,
    session::{Adapted, MayGoOn, Paid, Session},
};
use crate::{
    adapter::{Asks, Known, Output},
    harness::LiveAgent,
    runner::{AdapterSpec, SignInSpec},
};
use meh_acp::{
    AccountContext, AcpAdapter, AgentCapabilities, BridgeError, SpawnedAgent, SteeringMode,
    bridge::{BoxFuture, run_probe, run_session},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, StepStatus, TurnEnd},
    id::{ProfileId, ThreadId},
    profile::Account,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, duplex};

const SESSION: &str = "0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44";

fn pipe_pair() -> ((DuplexStream, DuplexStream), (DuplexStream, DuplexStream)) {
    let (a_to_b_w, a_to_b_r) = duplex(64 * 1024);
    let (b_to_a_w, b_to_a_r) = duplex(64 * 1024);
    ((b_to_a_r, a_to_b_w), (a_to_b_r, b_to_a_w))
}

struct FakeAcp {
    heard: Lines<BufReader<DuplexStream>>,
    says: DuplexStream,
}

impl FakeAcp {
    fn new(reader: DuplexStream, writer: DuplexStream) -> Self {
        Self {
            heard: BufReader::new(reader).lines(),
            says: writer,
        }
    }

    async fn hears(&mut self, method: &str) -> Value {
        let line = meh_testing::soon(self.heard.next_line())
            .await
            .unwrap()
            .unwrap();
        let msg: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(msg["method"], method, "{msg}");
        msg
    }

    async fn say(&mut self, msg: Value) {
        self.says
            .write_all(format!("{msg}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn answer(&mut self, asked: &Value, result: Value) {
        self.say(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result}))
            .await;
    }

    async fn update(&mut self, update: Value) {
        self.say(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": SESSION, "update": update}
        }))
        .await;
    }
}

struct TestAcpAdapter {
    streams: Mutex<VecDeque<(DuplexStream, DuplexStream)>>,
    who: Option<wire::Who>,
    files: Vec<PathBuf>,
}

impl TestAcpAdapter {
    fn new(
        streams: Vec<(DuplexStream, DuplexStream)>,
        who: Option<wire::Who>,
        files: Vec<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(streams.into()),
            who,
            files,
        })
    }

    fn take(&self) -> Result<SpawnedAgent, BridgeError> {
        let (r, w) = self
            .streams
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| BridgeError::internal("no stream"))?;
        Ok(SpawnedAgent::from_streams(r, w))
    }
}

impl AcpAdapter for TestAcpAdapter {
    fn name(&self) -> &str {
        "MockACP"
    }

    fn steering_mode(&self, _caps: &AgentCapabilities) -> SteeringMode {
        SteeringMode::SessionSteering
    }

    fn spawn_session<'a>(
        &'a self,
        _start: &'a wire::Start,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
        let res = self.take();
        Box::pin(async move { res })
    }

    fn spawn_probe<'a>(
        &'a self,
        _open: &'a wire::Open,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
        let res = self.take();
        Box::pin(async move { res })
    }

    fn who<'a>(
        &'a self,
        _ctx: &'a AccountContext,
    ) -> BoxFuture<'a, Result<Option<wire::Who>, BridgeError>> {
        let who = self.who.clone();
        Box::pin(async move { Ok(who) })
    }

    fn files<'a>(
        &'a self,
        _ctx: &'a AccountContext,
        _session: &'a str,
    ) -> BoxFuture<'a, Result<wire::Files, BridgeError>> {
        let records = self.files.clone();
        Box::pin(async move {
            Ok(wire::Files {
                records,
                leftovers: vec![],
            })
        })
    }
}

fn config_options(model: &str, effort: &str) -> Value {
    json!([
        {
            "id": "model",
            "category": "model",
            "currentValue": model,
            "options": [
                {"value": "acme-1", "name": "Acme 1"},
                {"value": "acme-2", "name": "Acme 2"}
            ]
        },
        {
            "id": "reasoning_effort",
            "category": "thought_level",
            "currentValue": effort,
            "options": [
                {"value": "low", "name": "low"},
                {"value": "medium", "name": "medium"},
                {"value": "high", "name": "high"}
            ]
        }
    ])
}

#[tokio::test]
async fn mehd_adapted_session_runs_full_turn_and_resume_through_acp_bridge() {
    let dana = Account::Subscription {
        email: Some("dana@acme.dev".to_owned()),
        plan: Some("Pro".to_owned()),
        organization: None,
    };
    let who = wire::Who::SignedIn(wire::SignedIn {
        email: Some("dana@acme.dev".to_owned()),
        plan: Some("Pro".to_owned()),
        organization: None,
    });
    let sign_in = SignInSpec {
        who: Some(dana),
        ..SignInSpec::default()
    };
    let spec = AdapterSpec {
        name: "MockACP".to_owned(),
        protocol: 2,
        ..AdapterSpec::default()
    };

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = TestAcpAdapter::new(vec![(acp_client_r, acp_client_w)], Some(who), vec![]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": true},
                "_meta": {"steering": {"supported": true}}
            }),
        )
        .await;
        let load = acp.hears("session/load").await;
        assert_eq!(load["params"]["sessionId"], SESSION);
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "Historical message that must be suppressed"}
        }))
        .await;
        acp.answer(
            &load,
            json!({"configOptions": config_options("acme-1", "medium")}),
        )
        .await;
        let set = acp.hears("session/set_config_option").await;
        assert_eq!(set["params"]["configId"], "reasoning_effort");
        assert_eq!(set["params"]["value"], "high");
        acp.answer(
            &set,
            json!({"configOptions": config_options("acme-1", "high")}),
        )
        .await;

        let prompt = acp.hears("session/prompt").await;
        acp.update(json!({
            "sessionUpdate": "session_info_update",
            "title": "Fix ACP bridge"
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c1",
            "title": "Run test",
            "kind": "execute",
            "status": "in_progress",
            "rawInput": {"command": "cargo test"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "rawOutput": {"output": "pass"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "Done!"}
        }))
        .await;
        acp.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 138,
                    "outputTokens": 17,
                    "cachedReadTokens": 10,
                    "cachedWriteTokens": 5,
                    "totalTokens": 155
                }
            }),
        )
        .await;
        acp
    });

    let start = wire::Start {
        protocol: 2,
        program: "/bin/mock".into(),
        folder: "/work/api".into(),
        keeps_in: "/tmp/kept".into(),
        session: Some(SESSION.to_owned()),
        choice: wire::Choice {
            model: "acme-1".to_owned(),
            effort: Some("high".to_owned()),
        },
        provider: None,
        pays: Some(wire::Pays::SignedIn { folder: None }),
        servers: vec![],
        skills: vec![],
        title: None,
        before: None,
    };
    let may_go_on: MayGoOn = Box::new(|| Box::pin(async {}));
    let (session, mut outputs) = Session::start(
        Paid {
            by: Some(sign_in),
            adapter: spec,
        },
        host_r,
        host_w,
        &start,
        may_go_on,
    )
    .await
    .unwrap();

    let live = Adapted {
        session,
        ends: Box::new(|| Box::pin(async { Ok(()) })),
        _door: None,
    };
    assert_eq!(live.session(), SESSION);
    assert!(live.capabilities().steer);
    assert!(live.capabilities().names_threads);

    live.send(
        "m1",
        &[Block::text("Please fix it")],
        &ModelChoice {
            model: "acme-1".to_owned(),
            effort: Some("high".to_owned()),
        },
    )
    .await
    .unwrap();

    let mut seen = vec![];
    loop {
        let out = meh_testing::soon(outputs.recv()).await.unwrap();
        let done = matches!(out, Output::Event(EventKind::TurnFinished { .. }));
        seen.push(out);
        if done {
            break;
        }
    }

    assert!(
        seen.iter()
            .any(|o| matches!(o, Output::Title(t) if t == "Fix ACP bridge"))
    );
    assert!(seen.iter().any(|o| matches!(
        o,
        Output::Heard { handover, is_saved: false } if handover == "m1"
    )));
    assert!(seen.iter().any(|o| matches!(
        o,
        Output::Event(EventKind::Step(step)) if step.status == StepStatus::Done && step.subject == "cargo test"
    )));
    assert!(seen.iter().any(|o| matches!(
        o,
        Output::Event(EventKind::AgentMessage { content, .. }) if content == &[Block::text("Done!")]
    )));
    assert!(!seen.iter().any(|o| matches!(
        o,
        Output::Event(EventKind::AgentMessage { content, .. })
            if content.iter().any(|b| format!("{b:?}").contains("Historical"))
    )));
    let Some(Output::Event(EventKind::TurnFinished { end, usage, .. })) = seen.last() else {
        panic!("expected TurnFinished: {seen:?}");
    };
    assert_eq!(*end, TurnEnd::Finished);
    assert_eq!(
        (
            usage.all.input,
            usage.all.output,
            usage.all.cache_read,
            usage.all.cache_write
        ),
        (123, 17, 10, 5)
    );

    drop(acp_task.await.unwrap());
    bridge.await.unwrap();
    drop(live);
}

#[tokio::test]
async fn mehd_adapted_probe_interoperates_with_acp_bridge() {
    let kept = meh_testing::TestDir::new();
    let session_dir = kept.join("session-state").join(SESSION);
    std::fs::create_dir_all(&session_dir).unwrap();

    let who = wire::Who::SignedIn(wire::SignedIn {
        email: Some("dana@acme.dev".to_owned()),
        plan: Some("Pro".to_owned()),
        organization: None,
    });
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = TestAcpAdapter::new(
        vec![(acp_client_r, acp_client_w)],
        Some(who),
        vec![session_dir.clone()],
    );
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));

    let spec = AdapterSpec {
        name: "MockACP".to_owned(),
        keeps_in: kept.to_path_buf(),
        protocol: 2,
        ..AdapterSpec::default()
    };
    let open = wire::Open {
        protocol: 2,
        program: "/bin/mock".into(),
        keeps_in: kept.to_path_buf(),
        provider: None,
        pays: Some(wire::Pays::SignedIn { folder: None }),
    };
    let probe = Probe::open(&spec, host_r, host_w, &open).await.unwrap();

    let account = probe.who().await.unwrap().unwrap();
    assert!(matches!(
        account,
        Account::Subscription { email: Some(email), .. } if email == "dana@acme.dev"
    ));

    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({"protocolVersion": 1, "agentCapabilities": {"sessionCapabilities": {"close": {}}}}),
        )
        .await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_options("acme-1", "medium")
            }),
        )
        .await;
        let set = acp.hears("session/set_config_option").await;
        acp.answer(
            &set,
            json!({"configOptions": config_options("acme-2", "high")}),
        )
        .await;
        let close = acp.hears("session/close").await;
        acp.answer(&close, json!({})).await;
    });

    let models = probe.models().await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "acme-1");
    assert_eq!(models[1].id, "acme-2");
    acp_task.await.unwrap();

    let files = probe.files(SESSION).await.unwrap();
    assert_eq!(files.records, [session_dir]);

    let known = probe
        .what_it_heard(&Asks {
            thread: ThreadId::made_at(1),
            profile: ProfileId::made_at(1),
            session: SESSION.to_owned(),
            handovers: vec!["m1".to_owned()],
            last_known: None,
        })
        .await
        .unwrap();
    assert_eq!(
        known,
        Known::Has {
            handovers: vec![],
            would_show_the_rest: false,
        }
    );

    drop(probe);
    bridge.await.unwrap();
}

#[tokio::test]
async fn mehd_adapted_session_and_probe_accept_nameless_declarative_acp_account() {
    struct NamelessDeclarativeAdapter {
        streams: Mutex<VecDeque<(DuplexStream, DuplexStream)>>,
    }
    impl AcpAdapter for NamelessDeclarativeAdapter {
        fn name(&self) -> &str {
            "NamelessACP"
        }
        fn verifies_who_on_session_open(&self) -> bool {
            true
        }
        fn spawn_session<'a>(
            &'a self,
            _start: &'a wire::Start,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            let (r, w) = self.streams.lock().unwrap().pop_front().unwrap();
            Box::pin(async move { Ok(SpawnedAgent::from_streams(r, w)) })
        }
        fn spawn_probe<'a>(
            &'a self,
            _open: &'a wire::Open,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            let (r, w) = self.streams.lock().unwrap().pop_front().unwrap();
            Box::pin(async move { Ok(SpawnedAgent::from_streams(r, w)) })
        }
        fn who<'a>(
            &'a self,
            ctx: &'a AccountContext,
        ) -> BoxFuture<'a, Result<Option<wire::Who>, BridgeError>> {
            Box::pin(async move {
                let open = wire::Open {
                    protocol: 2,
                    program: ctx.program.clone(),
                    keeps_in: ctx.keeps_in.clone(),
                    provider: ctx.provider.clone(),
                    pays: ctx.pays.clone(),
                };
                let spawned = self.spawn_probe(&open).await?;
                let (peer, _inc) = meh_harness::rpc::connect(spawned.reader, spawned.writer, None);
                let _ = meh_acp::protocol::initialize(
                    &peer,
                    self.client_version(),
                    &self.client_capabilities(),
                    None,
                )
                .await
                .map_err(|e| BridgeError::internal(e.to_string()))?;
                match peer
                    .request("session/new", json!({"cwd": "/tmp", "mcpServers": []}))
                    .await
                {
                    Ok(_) => Ok(Some(wire::Who::SignedIn(wire::SignedIn::default()))),
                    Err(meh_harness::rpc::RpcError::Refused(meh_acp::SIGN_IN_NEEDED, ..)) => {
                        Ok(None)
                    }
                    Err(e) => Err(BridgeError::internal(e.to_string())),
                }
            })
        }
    }

    let kept = meh_testing::TestDir::new();
    let spec = AdapterSpec {
        name: "NamelessACP".to_owned(),
        keeps_in: kept.to_path_buf(),
        protocol: 2,
        one_a_device: true,
        ..AdapterSpec::default()
    };

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = Arc::new(NamelessDeclarativeAdapter {
        streams: Mutex::new(VecDeque::from([(acp_cr, acp_cw)])),
    });
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_options("acme-1", "medium")
            }),
        )
        .await;
        acp
    });

    let start = wire::Start {
        protocol: 2,
        program: "/bin/mock".into(),
        folder: "/work/api".into(),
        keeps_in: kept.to_path_buf(),
        session: None,
        choice: wire::Choice {
            model: "acme-1".to_owned(),
            effort: None,
        },
        provider: None,
        pays: Some(wire::Pays::SignedIn {
            folder: Some(kept.to_path_buf()),
        }),
        servers: vec![],
        skills: vec![],
        title: None,
        before: None,
    };
    let sign_in = SignInSpec {
        who: Some(Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        }),
        ..SignInSpec::default()
    };
    let may_go_on: MayGoOn = Box::new(|| Box::pin(async {}));
    let (session, _outputs) = Session::start(
        Paid {
            by: Some(sign_in),
            adapter: spec.clone(),
        },
        host_r,
        host_w,
        &start,
        may_go_on,
    )
    .await
    .unwrap();
    drop(session);
    drop(acp_task.await.unwrap());
    bridge.await.unwrap();

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = Arc::new(NamelessDeclarativeAdapter {
        streams: Mutex::new(VecDeque::from([(acp_cr, acp_cw)])),
    });
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));
    let open = wire::Open {
        protocol: 2,
        program: "/bin/mock".into(),
        keeps_in: kept.to_path_buf(),
        provider: None,
        pays: Some(wire::Pays::SignedIn {
            folder: Some(kept.to_path_buf()),
        }),
    };
    let probe = Probe::open(&spec, host_r, host_w, &open).await.unwrap();
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.say(json!({
            "jsonrpc": "2.0",
            "id": new["id"],
            "error": {"code": meh_acp::SIGN_IN_NEEDED, "message": "sign in required"}
        }))
        .await;
    });
    assert_eq!(probe.who().await.unwrap(), None);
    acp_task.await.unwrap();
    drop(probe);
    bridge.await.unwrap();
}
