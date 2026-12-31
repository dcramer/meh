use super::*;
use std::collections::VecDeque;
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

    async fn refuse(&mut self, asked: &Value, code: i64, message: &str) {
        self.say(json!({"jsonrpc": "2.0", "id": asked["id"], "error": {"code": code, "message": message}}))
            .await;
    }

    async fn permission(&mut self, options: Value) -> Value {
        self.say(json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "session/request_permission",
            "params": {"sessionId": SESSION, "options": options}
        }))
        .await;
        let line = meh_testing::soon(self.heard.next_line())
            .await
            .unwrap()
            .unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], 99);
        reply["result"]["outcome"].clone()
    }

    async fn expect_permission_cancelled(&mut self) {
        let once = json!([{"optionId": "yes", "kind": "allow_once"}]);
        assert_eq!(self.permission(once).await, json!({"outcome": "cancelled"}));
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

struct MockAdapter {
    streams: Mutex<VecDeque<(DuplexStream, DuplexStream)>>,
    steering: SteeringMode,
    who: Option<wire::Who>,
}

impl MockAdapter {
    fn new(streams: Vec<(DuplexStream, DuplexStream)>) -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(streams.into()),
            steering: SteeringMode::SessionSteering,
            who: None,
        })
    }

    fn take_stream(&self) -> Result<SpawnedAgent, BridgeError> {
        let (r, w) = self
            .streams
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| BridgeError::internal("no mock stream left"))?;
        Ok(SpawnedAgent::from_streams(r, w))
    }
}

impl AcpAdapter for MockAdapter {
    fn name(&self) -> &str {
        "MockACP"
    }

    fn steering_mode(&self, _caps: &AgentCapabilities) -> SteeringMode {
        self.steering
    }

    fn spawn_session<'a>(
        &'a self,
        _start: &'a wire::Start,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
        let res = self.take_stream();
        Box::pin(async move { res })
    }

    fn spawn_probe<'a>(
        &'a self,
        _open: &'a wire::Open,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
        let res = self.take_stream();
        Box::pin(async move { res })
    }

    fn who<'a>(
        &'a self,
        _ctx: &'a AccountContext,
    ) -> BoxFuture<'a, Result<Option<wire::Who>, BridgeError>> {
        let who = self.who.clone();
        Box::pin(async move { Ok(who) })
    }
}

fn start_params(session: Option<&str>) -> Value {
    json!({
        "protocol": 2,
        "program": "/bin/mock",
        "folder": "/work/api",
        "keeps_in": "/tmp/kept",
        "session": session,
        "choice": {"model": "acme-1", "effort": "high"},
        "servers": [{"name": "meh", "command": "/bin/mehd", "args": ["mcp"], "environment": {}}],
        "skills": []
    })
}

fn config_with_effort(model: &str, effort: &str) -> Value {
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

async fn next_notification(
    incoming: &mut tokio::sync::mpsc::UnboundedReceiver<Incoming>,
) -> (String, Value) {
    loop {
        match meh_testing::soon(incoming.recv()).await.unwrap() {
            Incoming::Notification { method, params } => return (method, params),
            _ => continue,
        }
    }
}

#[tokio::test]
async fn runs_full_turn_with_config_options_tool_step_usage_and_steering() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        assert!(
            init["params"]["clientCapabilities"]
                .get("elicitation")
                .is_none()
        );
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true}
                },
                "_meta": {"steering": {"supported": true}}
            }),
        )
        .await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "medium")
            }),
        )
        .await;
        let set = acp.hears("session/set_config_option").await;
        assert_eq!(set["params"]["configId"], "reasoning_effort");
        assert_eq!(set["params"]["value"], "high");
        acp.answer(
            &set,
            json!({"configOptions": config_with_effort("acme-1", "high")}),
        )
        .await;

        let prompt = acp.hears("session/prompt").await;
        let choices = json!([
            {"optionId": "always", "kind": "allow_always"},
            {"optionId": "no", "kind": "reject_once"},
            {"optionId": "yes", "kind": "allow_once"}
        ]);
        assert_eq!(
            acp.permission(choices).await,
            json!({"outcome": "selected", "optionId": "yes"})
        );
        let permanent = json!([{"optionId": "always", "kind": "allow_always"}]);
        assert_eq!(
            acp.permission(permanent).await,
            json!({"outcome": "cancelled"})
        );
        acp.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "t1",
            "title": "Run tests",
            "kind": "execute",
            "status": "in_progress",
            "rawInput": {"command": "cargo test"}
        }))
        .await;
        let steer = acp.hears("_session/steering").await;
        assert_eq!(steer["params"]["prompt"][0]["text"], "Only unit tests");
        acp.answer(&steer, json!({"outcome": "injected"})).await;

        acp.update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "t1",
            "status": "completed",
            "rawOutput": {"output": "ok"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "All passed!"}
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

    let started: wire::Started = serde_json::from_value(
        host_peer
            .request(wire::START, start_params(None))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(started.session, SESSION);
    assert!(started.can.steer);
    assert!(started.can.names_threads);

    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    host_peer
        .request(
            wire::SAY,
            json!({
                "message": "m1",
                "content": [{"type": "text", "text": "Run tests"}],
                "choice": {"model": "acme-1", "effort": "high"}
            }),
        )
        .await
        .unwrap();

    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "turn_began");

    let (method, params) = next_notification(&mut host_in).await;
    assert_eq!(method, "heard");
    assert_eq!(params, json!({"message": "m1", "saved": false}));

    let (method, params) = next_notification(&mut host_in).await;
    assert_eq!(method, "step");
    assert_eq!(params["status"], "running");
    assert_eq!(params["subject"], "cargo test");

    host_peer
        .request(
            wire::STEER,
            json!({
                "message": "m2",
                "content": [{"type": "text", "text": "Only unit tests"}]
            }),
        )
        .await
        .unwrap();

    let mut methods = vec![];
    let turn_ended = loop {
        let (method, params) = next_notification(&mut host_in).await;
        if method == "turn_ended" {
            break params;
        }
        methods.push((method, params));
    };
    assert!(
        methods
            .iter()
            .any(|(m, p)| m == "heard" && p["message"] == "m2" && p["saved"] == false)
    );
    assert!(
        methods
            .iter()
            .any(|(m, p)| m == "wrote" && p["text"] == "All passed!")
    );
    assert_eq!(turn_ended["how"], "finished");
    assert_eq!(turn_ended["used"]["input"], 123);
    assert_eq!(turn_ended["used"]["output"], 17);
    assert_eq!(turn_ended["used"]["cache_read"], 10);
    assert_eq!(turn_ended["used"]["cache_write"], 5);

    drop(host_peer);
    drop(acp_task.await.unwrap());
    bridge.await.unwrap();
}

#[tokio::test]
async fn prefers_resume_without_authenticating_or_loading_history() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let (client, (r, w)) = pipe_pair();
    let bridge = tokio::spawn(run_session(
        MockAdapter::new(vec![client]),
        bridge_r,
        bridge_w,
    ));
    let (host, _incoming) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(r, w);
    let server = async {
        let init = acp.hears("initialize").await;
        acp.expect_permission_cancelled().await;
        let about = json!({
            "authMethods": [{"id": "login", "name": "Login"}],
            "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}}}
        });
        acp.answer(&init, about).await;
        let resume = acp.hears("session/resume").await;
        assert_eq!(resume["params"]["sessionId"], SESSION);
        assert_eq!(resume["params"]["cwd"], "/work/api");
        assert_eq!(resume["params"]["mcpServers"][0]["name"], "meh");
        acp.answer(
            &resume,
            json!({"configOptions": config_with_effort("acme-1", "high")}),
        )
        .await;
    };
    let (started, ()) = tokio::join!(
        meh_testing::soon(host.request(wire::START, start_params(Some(SESSION)))),
        server
    );
    assert_eq!(started.unwrap()["session"], SESSION);
    acp.expect_permission_cancelled().await;
    drop(host);
    bridge.await.unwrap();
}

#[tokio::test]
async fn refused_resume_falls_back_to_load_and_suppresses_replayed_updates() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({"protocolVersion": 1, "agentCapabilities": {
                "loadSession": true, "sessionCapabilities": {"resume": {}}
            }}),
        )
        .await;
        let resume = acp.hears("session/resume").await;
        acp.refuse(&resume, NO_METHOD, "unsupported").await;
        let load = acp.hears("session/load").await;
        assert_eq!(load["params"], resume["params"]);
        assert_eq!(load["params"]["sessionId"], SESSION);
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "Old replayed reply"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "session_info_update",
            "title": "Old title"
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "config_option_update",
            "configOptions": config_with_effort("acme-1", "high")
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "compaction_update",
            "compactionId": "replayed",
            "status": "completed"
        }))
        .await;
        acp.expect_permission_cancelled().await;

        acp.answer(&load, json!({})).await;
        acp
    });

    let started: wire::Started = serde_json::from_value(
        host_peer
            .request(wire::START, start_params(Some(SESSION)))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(started.session, SESSION);

    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    drop(host_peer);
    drop(acp_task.await.unwrap());
    bridge.await.unwrap();
}

#[tokio::test]
async fn maps_missing_session_and_unsupported_attachments_and_cancel_stop_reason() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": true, "audio": false, "embeddedContext": true}
                }
            }),
        )
        .await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "high")
            }),
        )
        .await;

        let prompt = acp.hears("session/prompt").await;
        let cancel = acp.hears("session/cancel").await;
        assert_eq!(cancel["params"]["sessionId"], SESSION);
        acp.expect_permission_cancelled().await;
        acp.answer(&prompt, json!({"stopReason": "cancelled"}))
            .await;
        acp
    });

    host_peer
        .request(wire::START, start_params(None))
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    let audio_err = host_peer
        .request(
            wire::SAY,
            json!({
                "message": "m_audio",
                "content": [{"type": "audio", "mime": "audio/wav", "data": {"base64": "YQ=="}}],
                "choice": {"model": "acme-1"}
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(audio_err, RpcError::Refused(wire::NEVER, ..)));

    host_peer
        .request(
            wire::SAY,
            json!({
                "message": "m_cancel",
                "content": [{"type": "text", "text": "Slow task"}],
                "choice": {"model": "acme-1"}
            }),
        )
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "turn_began");

    host_peer.request(wire::STOP, Value::Null).await.unwrap();

    let (method, params) = next_notification(&mut host_in).await;
    assert_eq!(method, "heard");
    assert_eq!(params, json!({"message": "m_cancel", "saved": false}));
    let (method, params) = next_notification(&mut host_in).await;
    assert_eq!(method, "turn_ended");
    assert_eq!(params["how"], "stopped");

    drop(host_peer);
    drop(acp_task.await.unwrap());
    bridge.await.unwrap();
}

#[tokio::test]
async fn emits_cut_off_when_acp_dies_mid_turn_without_marking_unheard_message_dropped() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "high")
            }),
        )
        .await;
        let _prompt = acp.hears("session/prompt").await;
        drop(acp);
    });

    host_peer
        .request(wire::START, start_params(None))
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    host_peer
        .request(
            wire::SAY,
            json!({
                "message": "m_crash",
                "content": [{"type": "text", "text": "Will crash"}],
                "choice": {"model": "acme-1"}
            }),
        )
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "turn_began");

    let (method, params) = next_notification(&mut host_in).await;
    assert_eq!(method, "cut_off");
    assert!(params["error"].as_str().unwrap().contains("MockACP"));

    acp_task.await.unwrap();
    bridge.await.unwrap();
}

#[tokio::test]
async fn only_missing_or_unsupported_sessions_are_gone() {
    let load = json!({"loadSession": true});
    let resume = json!({"sessionCapabilities": {"resume": {}}});
    let both = json!({"sessionCapabilities": {"resume": {}}, "loadSession": true});
    for (caps, method, code, expected) in [
        (load.clone(), "session/load", NOT_FOUND, wire::SESSION_GONE),
        (load, "session/load", SIGN_IN_NEEDED, wire::NOT_SIGNED_IN),
        (
            resume.clone(),
            "session/resume",
            NOT_FOUND,
            wire::SESSION_GONE,
        ),
        (resume, "session/resume", INTERNAL, INTERNAL),
        (both, "session/resume", SIGN_IN_NEEDED, wire::NOT_SIGNED_IN),
        (json!({}), "", 0, wire::SESSION_GONE),
    ] {
        let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
        let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
        let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
        let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

        let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
        let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

        let acp_task = tokio::spawn(async move {
            let init = acp.hears("initialize").await;
            acp.answer(
                &init,
                json!({"protocolVersion": 1, "agentCapabilities": caps}),
            )
            .await;
            if !method.is_empty() {
                let request = acp.hears(method).await;
                acp.refuse(&request, code, "refused").await;
            }
            acp
        });

        let err = host_peer
            .request(wire::START, start_params(Some(SESSION)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, RpcError::Refused(got, ..) if got == expected),
            "{err:?}"
        );

        drop(host_peer);
        acp_task.await.unwrap();
        bridge.await.unwrap();
    }
}

#[tokio::test]
async fn large_catalog_probes_only_forty_other_models_and_keeps_refusals() {
    let (client, (r, w)) = pipe_pair();
    let mut acp = FakeAcp::new(r, w);
    let adapter = MockAdapter::new(vec![client]);
    assert_eq!(adapter.max_models(), 5_000);
    let open: wire::Open = serde_json::from_value(
        json!({"protocol": 2, "program": "/bin/mock", "keeps_in": "/tmp/kept"}),
    )
    .unwrap();
    let ctx = AccountContext::from(&open);
    let closers = Arc::new(CloserRegistry::default());
    let server = async {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({"agentCapabilities": {"sessionCapabilities": {"close": {}}}}),
        )
        .await;
        let new = acp.hears("session/new").await;
        let mut options = config_with_effort("m449", "medium");
        let listed = [json!({"value": " "}), json!({"value": "m0"})]
            .into_iter()
            .chain((0..450).map(|i| json!({"value": format!("m{i}")})));
        options[0]["options"] = listed.collect();
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": options}),
        )
        .await;
        for i in 0..40 {
            let set = acp.hears("session/set_config_option").await;
            let model = format!("m{i}");
            assert_eq!(set["params"]["value"], model);
            if i == 0 {
                acp.refuse(&set, INTERNAL, "unavailable").await;
            } else {
                acp.answer(
                    &set,
                    json!({"configOptions": config_with_effort(&model, "high")}),
                )
                .await;
            }
        }
        let close = acp.hears("session/close").await;
        acp.answer(&close, json!({})).await;
    };
    let (models, ()) = tokio::join!(
        probe_models(adapter.as_ref(), &open, &ctx, &closers),
        server
    );
    let models = models.unwrap();
    assert_eq!(models.len(), 450);
    assert!(models[0].is_default);
    assert_eq!(models[0].id, "m449");
    assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
    assert_eq!(models[1].id, "m0");
    assert!(models[1].efforts.is_empty());
    assert_eq!(models[1].default_effort, None);
    assert_eq!(models[40].default_effort.as_deref(), Some("high"));
    assert!(
        models[41..]
            .iter()
            .all(|m| m.efforts.is_empty() && m.default_effort.is_none())
    );
}

#[tokio::test(start_paused = true)]
async fn effort_probes_share_a_deadline_and_keep_the_rest_of_the_catalog() {
    let ((r, w), (sr, sw)) = pipe_pair();
    let (peer, _incoming) = rpc::connect(r, w, None);
    let mut acp = FakeAcp::new(sr, sw);
    let mut options = config_with_effort("a", "medium");
    options[0]["options"] = ["b", "b", "", "c", "d", "e", "a"]
        .into_iter()
        .map(|id| json!({"value": id}))
        .collect();
    let opened = json!({"configOptions": options});
    let server = async {
        let first = acp.hears("session/set_config_option").await;
        assert_eq!(first["params"]["value"], "b");
        tokio::time::advance(Duration::from_secs(15)).await;
        acp.answer(
            &first,
            json!({"configOptions": config_with_effort("b", "high")}),
        )
        .await;
        let second = acp.hears("session/set_config_option").await;
        assert_eq!(second["params"]["value"], "c");
    };
    let start = tokio::time::Instant::now();
    let client = config_options::list_models(
        &peer,
        SESSION,
        &opened,
        4,
        40,
        config_options::RefusedModel::Keep,
    );
    let (models, ()) = tokio::join!(client, server);
    assert_eq!(start.elapsed(), Duration::from_secs(20));
    let models = models.unwrap();
    assert_eq!(models.len(), 4);
    assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
    assert_eq!(models[1].default_effort.as_deref(), Some("high"));
    assert!(models[2].efforts.is_empty());
    assert_eq!(models[3].id, "d");
    assert!(models[3].efforts.is_empty());
}

#[tokio::test]
async fn effort_probe_propagates_sign_in_required() {
    let ((r, w), (sr, sw)) = pipe_pair();
    let (peer, _incoming) = rpc::connect(r, w, None);
    let mut acp = FakeAcp::new(sr, sw);
    let opened = json!({"configOptions": config_with_effort("acme-1", "medium")});
    let server = async {
        let set = acp.hears("session/set_config_option").await;
        acp.refuse(&set, SIGN_IN_NEEDED, "signed out").await;
    };
    let client = config_options::list_models(
        &peer,
        SESSION,
        &opened,
        2,
        1,
        config_options::RefusedModel::Keep,
    );
    let (result, ()) = tokio::join!(client, server);
    assert!(matches!(result, Err(RpcError::Refused(SIGN_IN_NEEDED, ..))));
}

#[tokio::test]
async fn probe_lists_models_and_answers_one_shot_ask() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_models_cr, acp_models_cw), (acp_models_sr, acp_models_sw)) = pipe_pair();
    let ((acp_ask_cr, acp_ask_cw), (acp_ask_sr, acp_ask_sw)) = pipe_pair();
    let adapter = MockAdapter::new(vec![
        (acp_models_cr, acp_models_cw),
        (acp_ask_cr, acp_ask_cw),
    ]);
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));

    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);

    host_peer
        .request(
            wire::OPEN,
            json!({"protocol": 2, "program": "/bin/mock", "keeps_in": "/tmp/kept"}),
        )
        .await
        .unwrap();

    let mut acp_models = FakeAcp::new(acp_models_sr, acp_models_sw);
    let models_task = tokio::spawn(async move {
        let init = acp_models.hears("initialize").await;
        acp_models
            .answer(
                &init,
                json!({"protocolVersion": 1, "agentCapabilities": {"sessionCapabilities": {"close": {}}}}),
            )
            .await;
        let new = acp_models.hears("session/new").await;
        acp_models
            .answer(
                &new,
                json!({
                    "sessionId": SESSION,
                    "configOptions": config_with_effort("acme-1", "medium")
                }),
            )
            .await;
        let set = acp_models.hears("session/set_config_option").await;
        assert_eq!(set["params"]["value"], "acme-2");
        acp_models
            .answer(
                &set,
                json!({"configOptions": config_with_effort("acme-2", "low")}),
            )
            .await;
        let close = acp_models.hears("session/close").await;
        acp_models.answer(&close, json!({})).await;
    });

    let listed: wire::Models =
        serde_json::from_value(host_peer.request(wire::MODELS, json!({})).await.unwrap()).unwrap();
    assert_eq!(listed.models.len(), 2);
    assert_eq!(listed.models[0].id, "acme-1");
    assert_eq!(listed.models[0].efforts, ["low", "medium", "high"]);
    models_task.await.unwrap();

    let mut acp_ask = FakeAcp::new(acp_ask_sr, acp_ask_sw);
    let ask_task = tokio::spawn(async move {
        let init = acp_ask.hears("initialize").await;
        acp_ask.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp_ask.hears("session/new").await;
        acp_ask
            .answer(
                &new,
                json!({
                    "sessionId": SESSION,
                    "configOptions": config_with_effort("acme-1", "medium")
                }),
            )
            .await;
        let prompt = acp_ask.hears("session/prompt").await;
        acp_ask
            .update(json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "Fix the "}
            }))
            .await;
        acp_ask
            .update(json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "cart"}
            }))
            .await;
        acp_ask
            .answer(&prompt, json!({"stopReason": "end_turn"}))
            .await;
    });

    let replied: wire::Replied = serde_json::from_value(
        host_peer
            .request(
                wire::ASK,
                json!({"text": "Title for cart bug", "choice": {"model": "acme-1"}}),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(replied.text, "Fix the cart");
    ask_task.await.unwrap();

    let heard: wire::ItHeard = serde_json::from_value(
        host_peer
            .request(
                wire::WHAT_IT_HEARD,
                json!({"session": SESSION, "messages": ["m1"]}),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(!heard.knows_all);
    assert!(heard.messages.is_empty());

    drop(host_peer);
    bridge.await.unwrap();
}

#[tokio::test]
async fn stop_and_disconnect_are_not_blocked_by_pending_steering_and_cleanup_runs() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let closed_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));

    struct ClosingAdapter {
        stream: Mutex<Option<(DuplexStream, DuplexStream)>>,
        closed: Arc<std::sync::atomic::AtomicBool>,
    }
    impl AcpAdapter for ClosingAdapter {
        fn name(&self) -> &str {
            "ClosingACP"
        }
        fn steering_mode(&self, _caps: &AgentCapabilities) -> SteeringMode {
            SteeringMode::SessionSteering
        }
        fn spawn_session<'a>(
            &'a self,
            _start: &'a wire::Start,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            let (r, w) = self.stream.lock().unwrap().take().unwrap();
            let closed = self.closed.clone();
            let mut spawned = SpawnedAgent::from_streams(r, w);
            spawned.closer = Some(Box::new(move || {
                Box::pin(async move {
                    closed.store(true, std::sync::atomic::Ordering::SeqCst);
                })
            }));
            Box::pin(async move { Ok(spawned) })
        }
        fn spawn_probe<'a>(
            &'a self,
            _open: &'a wire::Open,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            Box::pin(async { Err(BridgeError::internal("unused")) })
        }
    }

    let adapter = Arc::new(ClosingAdapter {
        stream: Mutex::new(Some((acp_client_r, acp_client_w))),
        closed: closed_flag.clone(),
    });
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));
    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

    let steer_seen = Arc::new(Notify::new());
    let steer_seen_acp = steer_seen.clone();
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "_meta": {"steering": {"supported": true}}
            }),
        )
        .await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "high")
            }),
        )
        .await;
        let _prompt = acp.hears("session/prompt").await;
        let _steer = acp.hears("_session/steering").await;
        steer_seen_acp.notify_one();
        let cancel = acp.hears("session/cancel").await;
        assert_eq!(cancel["params"]["sessionId"], SESSION);
        acp
    });

    host_peer
        .request(wire::START, start_params(None))
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    host_peer
        .request(
            wire::SAY,
            json!({
                "message": "m1",
                "content": [{"type": "text", "text": "Work"}],
                "choice": {"model": "acme-1", "effort": "high"}
            }),
        )
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "turn_began");

    let steer_peer = host_peer.clone();
    let steer_task = tokio::spawn(async move {
        let _ = steer_peer
            .request(
                wire::STEER,
                json!({"message": "m2", "content": [{"type": "text", "text": "Stuck steer"}]}),
            )
            .await;
    });
    meh_testing::soon(steer_seen.notified()).await;

    meh_testing::soon(host_peer.request(wire::STOP, Value::Null))
        .await
        .unwrap();

    let _acp = meh_testing::soon(acp_task).await.unwrap();
    steer_task.abort();
    let _ = steer_task.await;
    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();
    assert!(closed_flag.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn spawn_command_terminates_child_process_group_on_host_disconnect() {
    let dir = meh_testing::TestDir::new();
    let pid_file = dir.join("child.pid");

    struct ChildAdapter {
        pid_file: PathBuf,
        spawned: Arc<Notify>,
    }
    impl AcpAdapter for ChildAdapter {
        fn name(&self) -> &str {
            "SleepACP"
        }
        fn spawn_session<'a>(
            &'a self,
            _start: &'a wire::Start,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            let script = format!(
                "trap '' TERM; echo $$ > '{}'; sleep 60",
                self.pid_file.display()
            );
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", &script]);
            let spawned = SpawnedAgent::spawn_command("SleepACP", &mut cmd, None);
            self.spawned.notify_one();
            Box::pin(async move { spawned })
        }
        fn spawn_probe<'a>(
            &'a self,
            _open: &'a wire::Open,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            Box::pin(async { Err(BridgeError::internal("unused")) })
        }
    }

    let spawned_notify = Arc::new(Notify::new());
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let bridge = tokio::spawn(run_session(
        Arc::new(ChildAdapter {
            pid_file: pid_file.clone(),
            spawned: spawned_notify.clone(),
        }),
        bridge_r,
        bridge_w,
    ));
    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);

    let start_peer = host_peer.clone();
    let start_task = tokio::spawn(async move {
        let _ = start_peer.request(wire::START, start_params(None)).await;
    });
    meh_testing::soon(spawned_notify.notified()).await;
    meh_testing::until(
        async || {
            std::fs::read_to_string(&pid_file)
                .ok()
                .filter(|s| !s.trim().is_empty())
        },
        Option::is_some,
    )
    .await;
    let pid = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .to_owned();

    start_task.abort();
    let _ = start_task.await;
    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();

    let alive = std::process::Command::new("kill")
        .args(["-0", &pid])
        .output()
        .unwrap()
        .status
        .success();
    assert!(!alive, "child process {pid} survived shutdown");
}

#[tokio::test]
async fn stop_during_pending_config_prevents_prompt_from_being_sent() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);
    let config_seen = Arc::new(Notify::new());
    let config_seen_acp = config_seen.clone();
    let release_config = Arc::new(Notify::new());
    let release_config_acp = release_config.clone();

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "high")
            }),
        )
        .await;

        let set = acp.hears("session/set_config_option").await;
        assert_eq!(set["params"]["value"], "acme-2");
        config_seen_acp.notify_one();
        release_config_acp.notified().await;
        acp.answer(
            &set,
            json!({"configOptions": config_with_effort("acme-2", "high")}),
        )
        .await;

        assert!(acp.heard.next_line().await.unwrap().is_none());
    });

    host_peer
        .request(wire::START, start_params(None))
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    let say_peer = host_peer.clone();
    let say_task = tokio::spawn(async move {
        say_peer
            .request(
                wire::SAY,
                json!({
                    "message": "m1",
                    "content": [{"type": "text", "text": "Should not run"}],
                    "choice": {"model": "acme-2", "effort": "high"}
                }),
            )
            .await
    });

    meh_testing::soon(config_seen.notified()).await;
    meh_testing::soon(host_peer.request(wire::STOP, Value::Null))
        .await
        .unwrap();
    release_config.notify_one();

    let err = meh_testing::soon(say_task).await.unwrap().unwrap_err();
    assert!(
        matches!(err, RpcError::Refused(wire::STOPPED, ..)),
        "{err:?}"
    );

    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();
    meh_testing::soon(acp_task).await.unwrap();
}

#[tokio::test]
async fn config_option_update_and_permission_request_during_set_config_option_do_not_deadlock() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "medium")
            }),
        )
        .await;

        let set = acp.hears("session/set_config_option").await;
        acp.update(json!({
            "sessionUpdate": "config_option_update",
            "configOptions": config_with_effort("acme-1", "high")
        }))
        .await;
        acp.expect_permission_cancelled().await;

        acp.answer(
            &set,
            json!({"configOptions": config_with_effort("acme-1", "high")}),
        )
        .await;
        acp
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn ask_fails_immediately_when_acp_crashes_before_replying() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));

    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
    host_peer
        .request(
            wire::OPEN,
            json!({"protocol": 2, "program": "/bin/mock", "keeps_in": "/tmp/kept"}),
        )
        .await
        .unwrap();

    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "medium")
            }),
        )
        .await;
        let _prompt = acp.hears("session/prompt").await;
        drop(acp);
    });

    let err = meh_testing::soon(host_peer.request(
        wire::ASK,
        json!({"text": "Title?", "choice": {"model": "acme-1"}}),
    ))
    .await
    .unwrap_err();
    assert!(matches!(err, RpcError::Refused(INTERNAL, ..)), "{err:?}");

    drop(host_peer);
    meh_testing::soon(acp_task).await.unwrap();
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn concurrent_probe_requests_clean_up_independently_and_disconnect_closes_ask() {
    struct TrackedProbeAdapter {
        streams: Mutex<
            VecDeque<(
                DuplexStream,
                DuplexStream,
                Arc<std::sync::atomic::AtomicBool>,
            )>,
        >,
    }
    impl AcpAdapter for TrackedProbeAdapter {
        fn name(&self) -> &str {
            "TrackedProbe"
        }
        fn spawn_session<'a>(
            &'a self,
            _start: &'a wire::Start,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            Box::pin(async { Err(BridgeError::internal("unused")) })
        }
        fn spawn_probe<'a>(
            &'a self,
            _open: &'a wire::Open,
        ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
            let (r, w, closed) = self.streams.lock().unwrap().pop_front().unwrap();
            let mut spawned = SpawnedAgent::from_streams(r, w);
            spawned.closer = Some(Box::new(move || {
                Box::pin(async move {
                    closed.store(true, std::sync::atomic::Ordering::SeqCst);
                })
            }));
            Box::pin(async move { Ok(spawned) })
        }
    }

    let closed_a = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed_b = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed_ask = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((a_cr, a_cw), (a_sr, a_sw)) = pipe_pair();
    let ((b_cr, b_cw), (b_sr, b_sw)) = pipe_pair();
    let ((ask_cr, ask_cw), (ask_sr, ask_sw)) = pipe_pair();

    let adapter = Arc::new(TrackedProbeAdapter {
        streams: Mutex::new(VecDeque::from([
            (a_cr, a_cw, closed_a.clone()),
            (b_cr, b_cw, closed_b.clone()),
            (ask_cr, ask_cw, closed_ask.clone()),
        ])),
    });
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));
    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
    host_peer
        .request(
            wire::OPEN,
            json!({"protocol": 2, "program": "/bin/mock", "keeps_in": "/tmp/kept"}),
        )
        .await
        .unwrap();

    let release_b = Arc::new(Notify::new());
    let release_b_acp = release_b.clone();
    let b_started = Arc::new(Notify::new());
    let b_started_acp = b_started.clone();

    let mut acp_a = FakeAcp::new(a_sr, a_sw);
    let task_a = tokio::spawn(async move {
        let init = acp_a.hears("initialize").await;
        acp_a.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp_a.hears("session/new").await;
        acp_a
            .answer(
                &new,
                json!({
                    "sessionId": SESSION,
                    "models": {
                        "currentModelId": "acme-1",
                        "availableModels": [{"modelId": "acme-1", "name": "Acme 1"}]
                    }
                }),
            )
            .await;
    });

    let mut acp_b = FakeAcp::new(b_sr, b_sw);
    let task_b = tokio::spawn(async move {
        let init = acp_b.hears("initialize").await;
        b_started_acp.notify_one();
        release_b_acp.notified().await;
        acp_b.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp_b.hears("session/new").await;
        acp_b
            .answer(
                &new,
                json!({
                    "sessionId": SESSION,
                    "models": {
                        "currentModelId": "acme-2",
                        "availableModels": [{"modelId": "acme-2", "name": "Acme 2"}]
                    }
                }),
            )
            .await;
    });

    let peer_a = host_peer.clone();
    let req_a = tokio::spawn(async move { peer_a.request(wire::MODELS, json!({})).await });
    let peer_b = host_peer.clone();
    let req_b = tokio::spawn(async move { peer_b.request(wire::MODELS, json!({})).await });

    meh_testing::soon(b_started.notified()).await;
    meh_testing::soon(req_a).await.unwrap().unwrap();
    assert!(closed_a.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!closed_b.load(std::sync::atomic::Ordering::SeqCst));

    release_b.notify_one();
    meh_testing::soon(req_b).await.unwrap().unwrap();
    assert!(closed_b.load(std::sync::atomic::Ordering::SeqCst));
    meh_testing::soon(task_a).await.unwrap();
    meh_testing::soon(task_b).await.unwrap();

    let ask_seen = Arc::new(Notify::new());
    let ask_seen_acp = ask_seen.clone();
    let mut acp_ask = FakeAcp::new(ask_sr, ask_sw);
    let task_ask = tokio::spawn(async move {
        let init = acp_ask.hears("initialize").await;
        ask_seen_acp.notify_one();
        let _ = init;
        acp_ask
    });

    let peer_ask = host_peer.clone();
    let req_ask = tokio::spawn(async move {
        let _ = peer_ask
            .request(
                wire::ASK,
                json!({"text": "Stuck ask", "choice": {"model": "acme-1"}}),
            )
            .await;
    });
    meh_testing::soon(ask_seen.notified()).await;
    req_ask.abort();
    let _ = req_ask.await;
    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();
    assert!(closed_ask.load(std::sync::atomic::Ordering::SeqCst));
    drop(meh_testing::soon(task_ask).await.unwrap());
}

#[tokio::test]
async fn skills_are_forwarded_via_additional_directories_only_when_advertised() {
    for advertised in [true, false] {
        let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
        let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
        let adapter = MockAdapter::new(vec![(acp_cr, acp_cw)]);
        let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

        let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
        let mut acp = FakeAcp::new(acp_sr, acp_sw);
        let acp_task = tokio::spawn(async move {
            let init = acp.hears("initialize").await;
            let caps = if advertised {
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {"sessionCapabilities": {"additionalDirectories": {}}}
                })
            } else {
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {"sessionCapabilities": {"additionalDirectories": false}}
                })
            };
            acp.answer(&init, caps).await;
            let new = acp.hears("session/new").await;
            if advertised {
                assert_eq!(
                    new["params"]["additionalDirectories"],
                    json!(["/tmp/skill-a", "/tmp/skill-b"])
                );
            } else {
                assert!(new["params"].get("additionalDirectories").is_none());
            }
            acp.answer(
                &new,
                json!({
                    "sessionId": SESSION,
                    "configOptions": config_with_effort("acme-1", "high")
                }),
            )
            .await;
            acp
        });

        let mut start = start_params(None);
        start["skills"] = json!(["/tmp/skill-a", "/tmp/skill-b"]);
        meh_testing::soon(host_peer.request(wire::START, start))
            .await
            .unwrap();
        let (method, _) = next_notification(&mut host_in).await;
        assert_eq!(method, "rests");

        drop(host_peer);
        drop(meh_testing::soon(acp_task).await.unwrap());
        meh_testing::soon(bridge).await.unwrap();
    }
}

#[tokio::test]
async fn verifies_who_on_session_open_avoids_double_spawn_and_uses_auth_status_or_watched_files() {
    struct DeclarativeMock {
        streams: Mutex<VecDeque<(DuplexStream, DuplexStream)>>,
        watched: Vec<String>,
        who_calls: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl AcpAdapter for DeclarativeMock {
        fn name(&self) -> &str {
            "DeclACP"
        }
        fn verifies_who_on_session_open(&self) -> bool {
            true
        }
        fn watched_files(&self) -> &[String] {
            &self.watched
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
            self.who_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move { probe_who_via_acp(self, ctx).await })
        }
    }

    let kept = meh_testing::TestDir::new();
    let config_file = kept.join("config.json");
    std::fs::write(&config_file, "{}").unwrap();

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let who_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let adapter = Arc::new(DeclarativeMock {
        streams: Mutex::new(VecDeque::from([(acp_cr, acp_cw)])),
        watched: vec!["config.json".to_owned()],
        who_calls: who_calls.clone(),
    });
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));
    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "high")
            }),
        )
        .await;
        acp
    });

    let mut start = start_params(None);
    start["keeps_in"] = json!(kept.to_path_buf());
    start["pays"] = json!({"signed_in": {"folder": kept.to_path_buf()}});
    let started: wire::Started = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::START, start))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(who_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        started.who,
        Some(wire::Who::SignedIn(wire::SignedIn::default()))
    );
    let (method, _) = next_notification(&mut host_in).await;
    assert_eq!(method, "rests");

    let is_in: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        is_in.who,
        Some(wire::Who::SignedIn(wire::SignedIn::default()))
    );

    std::fs::remove_file(&config_file).unwrap();
    let is_in: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(is_in.who, None);

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((s1_cr, s1_cw), (s1_sr, s1_sw)) = pipe_pair();
    let ((s2_cr, s2_cw), (s2_sr, s2_sw)) = pipe_pair();
    let ((s3_cr, s3_cw), (s3_sr, s3_sw)) = pipe_pair();
    let adapter = Arc::new(DeclarativeMock {
        streams: Mutex::new(VecDeque::from([
            (s1_cr, s1_cw),
            (s2_cr, s2_cw),
            (s3_cr, s3_cw),
        ])),
        watched: vec![],
        who_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    });
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));
    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
    host_peer
        .request(
            wire::OPEN,
            json!({
                "protocol": 2,
                "program": "/bin/mock",
                "keeps_in": kept.to_path_buf(),
                "pays": {"signed_in": {"folder": kept.to_path_buf()}}
            }),
        )
        .await
        .unwrap();

    let mut acp1 = FakeAcp::new(s1_sr, s1_sw);
    let t1 = tokio::spawn(async move {
        let init = acp1.hears("initialize").await;
        acp1.answer(
            &init,
            json!({"protocolVersion": 1, "agentCapabilities": {"auth": {"status": true}}}),
        )
        .await;
        let status = acp1.hears("auth/status").await;
        acp1.answer(&status, json!({"authenticated": true})).await;
    });
    let who1: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        who1.who,
        Some(wire::Who::SignedIn(wire::SignedIn::default()))
    );
    meh_testing::soon(t1).await.unwrap();

    let mut acp2 = FakeAcp::new(s2_sr, s2_sw);
    let t2 = tokio::spawn(async move {
        let init = acp2.hears("initialize").await;
        acp2.answer(
            &init,
            json!({"protocolVersion": 1, "agentCapabilities": {"sessionCapabilities": {"close": {}}}}),
        )
        .await;
        let new = acp2.hears("session/new").await;
        acp2.answer(&new, json!({"sessionId": SESSION})).await;
        let close = acp2.hears("session/close").await;
        acp2.answer(&close, json!({})).await;
    });
    let who2: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        who2.who,
        Some(wire::Who::SignedIn(wire::SignedIn::default()))
    );
    meh_testing::soon(t2).await.unwrap();

    let mut acp3 = FakeAcp::new(s3_sr, s3_sw);
    let t3 = tokio::spawn(async move {
        let init = acp3.hears("initialize").await;
        acp3.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp3.hears("session/new").await;
        acp3.say(json!({
            "jsonrpc": "2.0",
            "id": new["id"],
            "error": {"code": SIGN_IN_NEEDED, "message": "please sign in"}
        }))
        .await;
    });
    let who3: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(who3.who, None);
    meh_testing::soon(t3).await.unwrap();

    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((w1_cr, w1_cw), (w1_sr, w1_sw)) = pipe_pair();
    let ((w2_cr, w2_cw), (w2_sr, w2_sw)) = pipe_pair();
    let adapter = Arc::new(DeclarativeMock {
        streams: Mutex::new(VecDeque::from([(w1_cr, w1_cw), (w2_cr, w2_cw)])),
        watched: vec!["config.json".to_owned()],
        who_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    });
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));
    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
    host_peer
        .request(
            wire::OPEN,
            json!({
                "protocol": 2,
                "program": "/bin/mock",
                "keeps_in": kept.to_path_buf(),
                "pays": {"signed_in": {"folder": kept.to_path_buf()}}
            }),
        )
        .await
        .unwrap();

    let mut acp_missing = FakeAcp::new(w1_sr, w1_sw);
    let t_missing = tokio::spawn(async move {
        let init = acp_missing.hears("initialize").await;
        acp_missing
            .answer(&init, json!({"protocolVersion": 1}))
            .await;
    });
    let who_missing: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(who_missing.who, None);
    meh_testing::soon(t_missing).await.unwrap();

    std::fs::write(&config_file, "{}").unwrap();
    let mut acp_present = FakeAcp::new(w2_sr, w2_sw);
    let t_present = tokio::spawn(async move {
        let init = acp_present.hears("initialize").await;
        acp_present
            .answer(&init, json!({"protocolVersion": 1}))
            .await;
        let new = acp_present.hears("session/new").await;
        acp_present
            .answer(&new, json!({"sessionId": SESSION}))
            .await;
    });
    let who_present: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        who_present.who,
        Some(wire::Who::SignedIn(wire::SignedIn::default()))
    );
    meh_testing::soon(t_present).await.unwrap();
    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();
}

#[test]
fn ensure_seed_files_is_idempotent_and_preserves_existing_files() {
    let dir = meh_testing::TestDir::new();
    let home = dir.join("account");
    let seeds = std::collections::BTreeMap::from([
        ("settings.json".to_owned(), r#"{"seeded":true}"#.to_owned()),
        ("other.json".to_owned(), "{}".to_owned()),
    ]);
    crate::ensure_seed_files(&home, &seeds).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("settings.json")).unwrap(),
        r#"{"seeded":true}"#
    );
    std::fs::write(home.join("settings.json"), r#"{"custom":1}"#).unwrap();
    crate::ensure_seed_files(&home, &seeds).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("settings.json")).unwrap(),
        r#"{"custom":1}"#
    );
}

#[tokio::test]
async fn stop_before_activity_then_eof_is_cancellation_aware() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_client_r, acp_client_w), (acp_server_r, acp_server_w)) = pipe_pair();
    let adapter = MockAdapter::new(vec![(acp_client_r, acp_client_w)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_server_r, acp_server_w);
    let prompt_seen = Arc::new(Notify::new());
    let prompt_seen_acp = prompt_seen.clone();
    let release = Arc::new(Notify::new());
    let release_acp = release.clone();
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({
                "sessionId": SESSION,
                "configOptions": config_with_effort("acme-1", "high")
            }),
        )
        .await;
        let _prompt = acp.hears("session/prompt").await;
        prompt_seen_acp.notify_one();
        release_acp.notified().await;
        drop(acp);
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");
    meh_testing::soon(host_peer.request(
        wire::SAY,
        json!({
            "message": "m1",
            "content": [{"type": "text", "text": "Work"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    meh_testing::soon(prompt_seen.notified()).await;
    meh_testing::soon(host_peer.request(wire::STOP, Value::Null))
        .await
        .unwrap();
    release.notify_one();
    let (method, params) = next_notification(&mut host_in).await;
    assert_eq!(method, "cut_off");
    let error = params["error"].as_str().unwrap();
    assert!(error.contains("stopped"), "{error}");
    assert!(!error.contains("unexpectedly"), "{error}");

    drop(host_peer);
    meh_testing::soon(acp_task).await.unwrap();
    meh_testing::soon(bridge).await.unwrap();
}
