use super::*;
use crate::{DeclarativeAdapter, DeclarativeConfig, declarative::ACP_RULES};
use meh_proto::event::{PlanStatus, StepKind, StepStatus};
use std::collections::{BTreeMap, VecDeque};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

const SESSION: &str = "0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44";

fn pipe_pair() -> ((DuplexStream, DuplexStream), (DuplexStream, DuplexStream)) {
    let (a_to_b_w, a_to_b_r) = duplex(64 * 1024);
    let (b_to_a_w, b_to_a_r) = duplex(64 * 1024);
    ((b_to_a_r, a_to_b_w), (a_to_b_r, b_to_a_w))
}

struct FakeAcp {
    heard: Lines<BufReader<DuplexStream>>,
    says: DuplexStream,
    next_id: u64,
}

impl FakeAcp {
    fn new(reader: DuplexStream, writer: DuplexStream) -> Self {
        Self {
            heard: BufReader::new(reader).lines(),
            says: writer,
            next_id: 100,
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
        self.say(json!({
            "jsonrpc": "2.0",
            "id": asked["id"],
            "error": {"code": code, "message": message}
        }))
        .await;
    }

    async fn request_client(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.say(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        let line = meh_testing::soon(self.heard.next_line())
            .await
            .unwrap()
            .unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], id, "{reply}");
        reply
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

struct SpecAdapter {
    streams: Mutex<VecDeque<(DuplexStream, DuplexStream)>>,
    auth_method: Option<String>,
    auto_approve: bool,
    verifies_who: bool,
}

impl SpecAdapter {
    fn new(streams: Vec<(DuplexStream, DuplexStream)>) -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(streams.into()),
            auth_method: None,
            auto_approve: true,
            verifies_who: true,
        })
    }

    fn with_auth(
        streams: Vec<(DuplexStream, DuplexStream)>,
        auth_method: Option<&str>,
        auto_approve: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(streams.into()),
            auth_method: auth_method.map(str::to_owned),
            auto_approve,
            verifies_who: true,
        })
    }

    fn take(&self) -> Result<SpawnedAgent, BridgeError> {
        let (r, w) = self
            .streams
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| BridgeError::internal("no mock stream left"))?;
        let mut spawned = SpawnedAgent::from_streams(r, w);
        spawned.auth_method = self.auth_method.clone();
        Ok(spawned)
    }
}

impl AcpAdapter for SpecAdapter {
    fn name(&self) -> &str {
        "SpecACP"
    }

    fn terms_rules(&self) -> Option<Rules> {
        Some(ACP_RULES)
    }

    fn auto_approve_permissions(&self) -> bool {
        self.auto_approve
    }

    fn steering_mode(&self, caps: &AgentCapabilities) -> SteeringMode {
        if caps.steering_supported {
            SteeringMode::SessionSteering
        } else {
            SteeringMode::None
        }
    }

    fn verifies_who_on_session_open(&self) -> bool {
        self.verifies_who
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
        ctx: &'a AccountContext,
    ) -> BoxFuture<'a, Result<Option<wire::Who>, BridgeError>> {
        Box::pin(async move { probe_who_via_acp(self, ctx).await })
    }
}

fn start_params(session: Option<&str>) -> Value {
    json!({
        "protocol": 2,
        "program": "/bin/spec-acp",
        "folder": "/work/repo",
        "keeps_in": "/tmp/kept",
        "session": session,
        "choice": {"model": "acme-1", "effort": "high"},
        "pays": {"signed_in": {"folder": "/tmp/kept"}},
        "servers": [{
            "name": "meh",
            "command": "/bin/mehd",
            "args": ["mcp"],
            "environment": {"MEH_SOCKET": "/tmp/s"}
        }],
        "skills": ["/tmp/skill-1"]
    })
}

fn config_opts(model: &str, effort: &str) -> Value {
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
            "id": "thought_level",
            "category": "thought_level",
            "currentValue": effort,
            "options": [
                {"value": "low", "name": "low"},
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

async fn collect_until_turn_ended(
    incoming: &mut tokio::sync::mpsc::UnboundedReceiver<Incoming>,
) -> Vec<(String, Value)> {
    let mut events = vec![];
    loop {
        let (method, params) = next_notification(incoming).await;
        let done = method == "turn_ended";
        events.push((method, params));
        if done {
            let (rests, _) = next_notification(incoming).await;
            assert_eq!(rests, "rests");
            return events;
        }
    }
}

#[tokio::test]
async fn acp_rules_permit_every_outbound_acp_method_across_session_and_probe() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::with_auth(vec![(acp_cr, acp_cw)], Some("oauth"), true);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);

    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        assert_eq!(init["params"]["protocolVersion"], 1);
        assert_eq!(init["params"]["clientInfo"]["name"], "meh");
        assert_eq!(
            init["params"]["clientCapabilities"]["fs"],
            json!({"readTextFile": false, "writeTextFile": false})
        );
        assert_eq!(init["params"]["clientCapabilities"]["terminal"], false);
        assert_eq!(
            init["params"]["clientCapabilities"]["session"],
            json!({"compaction": {}})
        );
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "authMethods": [{"id": "oauth", "name": "OAuth"}],
                "agentCapabilities": {
                    "loadSession": true,
                    "auth": {"status": true},
                    "sessionCapabilities": {
                        "close": {},
                        "additionalDirectories": {}
                    }
                },
                "_meta": {"steering": {"supported": true}}
            }),
        )
        .await;

        let auth = acp.hears("authenticate").await;
        assert_eq!(auth["params"]["methodId"], "oauth");
        acp.answer(&auth, json!({})).await;

        let new = acp.hears("session/new").await;
        assert_eq!(new["params"]["cwd"], "/work/repo");
        assert_eq!(
            new["params"]["additionalDirectories"],
            json!(["/tmp/skill-1"])
        );
        assert_eq!(
            new["params"]["mcpServers"],
            json!([{
                "name": "meh",
                "command": "/bin/mehd",
                "args": ["mcp"],
                "env": [{"name": "MEH_SOCKET", "value": "/tmp/s"}]
            }])
        );
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "low")}),
        )
        .await;

        let set_cfg = acp.hears("session/set_config_option").await;
        assert_eq!(set_cfg["params"]["configId"], "thought_level");
        assert_eq!(set_cfg["params"]["value"], "high");
        acp.answer(
            &set_cfg,
            json!({"configOptions": config_opts("acme-1", "high")}),
        )
        .await;

        let status = acp.hears("auth/status").await;
        acp.answer(&status, json!({"authenticated": true})).await;

        let prompt = acp.hears("session/prompt").await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "Working"}
        }))
        .await;

        let steer = acp.hears("_session/steering").await;
        assert_eq!(steer["params"]["sessionId"], SESSION);
        acp.answer(&steer, json!({"outcome": "injected"})).await;

        let cancel = acp.hears("session/cancel").await;
        assert_eq!(cancel["params"]["sessionId"], SESSION);
        acp.answer(&prompt, json!({"stopReason": "cancelled"}))
            .await;

        let close = acp.hears("session/close").await;
        assert_eq!(close["params"]["sessionId"], SESSION);
        acp.answer(&close, json!({})).await;
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");

    let who: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        who.who,
        Some(wire::Who::SignedIn(wire::SignedIn::default()))
    );

    meh_testing::soon(host_peer.request(
        wire::SAY,
        json!({
            "message": "m1",
            "content": [{"type": "text", "text": "Go"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");

    meh_testing::soon(host_peer.request(
        wire::STEER,
        json!({"message": "m2", "content": [{"type": "text", "text": "Pivot"}]}),
    ))
    .await
    .unwrap();
    meh_testing::soon(host_peer.request(wire::STOP, Value::Null))
        .await
        .unwrap();

    let events = collect_until_turn_ended(&mut host_in).await;
    assert!(
        events
            .iter()
            .any(|(m, p)| m == "turn_ended" && p["how"] == "stopped")
    );

    drop(host_peer);
    meh_testing::soon(acp_task).await.unwrap();
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_sign_in_errors_map_consistently_across_lifecycle_methods() {
    for failing_step in [
        "initialize",
        "authenticate",
        "session/new",
        "session/resume",
    ] {
        let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
        let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
        let auth = (failing_step == "authenticate").then_some("oauth");
        let adapter = SpecAdapter::with_auth(vec![(acp_cr, acp_cw)], auth, true);
        let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

        let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
        let mut acp = FakeAcp::new(acp_sr, acp_sw);
        let acp_task = tokio::spawn(async move {
            let init = acp.hears("initialize").await;
            if failing_step == "initialize" {
                acp.refuse(&init, SIGN_IN_NEEDED, "sign in first").await;
                return;
            }
            acp.answer(
                &init,
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "loadSession": true,
                        "sessionCapabilities": {"resume": {}}
                    }
                }),
            )
            .await;
            if failing_step == "authenticate" {
                let auth = acp.hears("authenticate").await;
                acp.refuse(&auth, SIGN_IN_NEEDED, "bad token").await;
                return;
            }
            let req = acp.hears(failing_step).await;
            acp.refuse(&req, SIGN_IN_NEEDED, "auth required").await;
        });

        let resume = (failing_step == "session/resume").then_some(SESSION);
        let err = meh_testing::soon(host_peer.request(wire::START, start_params(resume)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, RpcError::Refused(wire::NOT_SIGNED_IN, ..)),
            "{failing_step}: {err:?}"
        );
        drop(host_peer);
        meh_testing::soon(acp_task).await.unwrap();
        meh_testing::soon(bridge).await.unwrap();
    }

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));
    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
    host_peer
        .request(
            wire::OPEN,
            json!({
                "protocol": 2,
                "program": "/bin/spec-acp",
                "keeps_in": "/tmp/kept",
                "pays": {"signed_in": {"folder": "/tmp/kept"}}
            }),
        )
        .await
        .unwrap();
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.refuse(&init, SIGN_IN_NEEDED, "not authenticated").await;
    });
    let who: wire::IsIn = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::WHO, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(who.who, None);
    meh_testing::soon(acp_task).await.unwrap();
    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_load_only_agent_loads_directly_suppresses_replay_and_closes_on_shutdown() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {
                    "loadSession": true,
                    "sessionCapabilities": {"close": true}
                }
            }),
        )
        .await;
        let load = acp.hears("session/load").await;
        assert_eq!(load["params"]["sessionId"], SESSION);
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "Old history must be suppressed"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "old-call",
            "title": "Old tool",
            "kind": "read",
            "status": "completed"
        }))
        .await;
        acp.answer(
            &load,
            json!({"configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let close = acp.hears("session/close").await;
        assert_eq!(close["params"]["sessionId"], SESSION);
        acp.answer(&close, json!({})).await;
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(Some(SESSION))))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");
    assert!(host_in.try_recv().is_err());

    drop(host_peer);
    meh_testing::soon(acp_task).await.unwrap();
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_prompt_content_modalities_follow_prompt_capabilities() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {
                    "promptCapabilities": {
                        "image": true,
                        "audio": false,
                        "embeddedContext": true
                    }
                }
            }),
        )
        .await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;

        let prompt = acp.hears("session/prompt").await;
        assert_eq!(
            prompt["params"]["prompt"],
            json!([
                {"type": "text", "text": "Part A\n\nPart B"},
                {"type": "image", "mimeType": "image/png", "data": "iVBORw=="},
                {"type": "resource_link", "uri": "file:///work/a.rs", "name": "a.rs"},
                {"type": "resource", "resource": {"uri": "file:///work/b.txt", "mimeType": "text/plain", "text": "hello"}},
                {"type": "resource", "resource": {"uri": "file:///work/c.bin", "mimeType": "application/octet-stream", "blob": "AQID"}}
            ])
        );
        acp.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        acp
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");

    let audio_err = meh_testing::soon(host_peer.request(
        wire::SAY,
        json!({
            "message": "m-audio",
            "content": [{"type": "audio", "mime": "audio/wav", "data": {"base64": "YQ=="}}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap_err();
    assert!(
        matches!(audio_err, RpcError::Refused(wire::NEVER, ..)),
        "{audio_err:?}"
    );

    meh_testing::soon(host_peer.request(
        wire::SAY,
        json!({
            "message": "m-all",
            "content": [
                {"type": "text", "text": "Part A"},
                {"type": "text", "text": "Part B"},
                {"type": "image", "mime": "image/png", "data": {"base64": "iVBORw=="}},
                {"type": "resource_link", "uri": "file:///work/a.rs", "name": "a.rs"},
                {"type": "resource", "uri": "file:///work/b.txt", "mime": "text/plain", "data": {"text": "hello"}},
                {"type": "resource", "uri": "file:///work/c.bin", "mime": "application/octet-stream", "data": {"base64": "AQID"}}
            ],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let events = collect_until_turn_ended(&mut host_in).await;
    assert!(
        events
            .iter()
            .any(|(m, p)| m == "turn_ended" && p["how"] == "finished")
    );

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_all_stop_reasons_and_prompt_sign_out_map_to_protocol_2() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;

        for reason in [
            "end_turn",
            "cancelled",
            "max_tokens",
            "max_turn_requests",
            "refusal",
        ] {
            let prompt = acp.hears("session/prompt").await;
            acp.answer(&prompt, json!({"stopReason": reason})).await;
        }
        let prompt = acp.hears("session/prompt").await;
        acp.refuse(&prompt, SIGN_IN_NEEDED, "token expired").await;
        acp
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");

    let cases = [
        ("m1", "finished", false, false),
        ("m2", "stopped", false, false),
        ("m3", "failed", false, false),
        ("m4", "failed", false, false),
        ("m5", "failed", true, false),
        ("m6", "stopped", false, true),
    ];
    for (id, expected_how, expect_blocked, expect_signed_out) in cases {
        meh_testing::soon(host_peer.request(
            wire::SAY,
            json!({
                "message": id,
                "content": [{"type": "text", "text": id}],
                "choice": {"model": "acme-1", "effort": "high"}
            }),
        ))
        .await
        .unwrap();
        let (began, _) = next_notification(&mut host_in).await;
        assert_eq!(began, "turn_began");
        let events = collect_until_turn_ended(&mut host_in).await;
        assert_eq!(
            events.iter().any(|(m, _)| m == "blocked"),
            expect_blocked,
            "{id}: {events:?}"
        );
        assert_eq!(
            events.iter().any(|(m, _)| m == "signed_out"),
            expect_signed_out,
            "{id}: {events:?}"
        );
        let ended = events
            .iter()
            .find_map(|(m, p)| (m == "turn_ended").then_some(p))
            .unwrap();
        assert_eq!(ended["how"], expected_how, "{id}: {ended}");
        if expected_how == "failed" {
            assert!(
                ended["error"].as_str().is_some_and(|e| !e.is_empty()),
                "{id}: {ended}"
            );
        }
    }

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_all_session_updates_tool_kinds_permissions_and_client_method_refusals() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;

        let prompt = acp.hears("session/prompt").await;

        let perm_once = acp
            .request_client(
                "session/request_permission",
                json!({
                    "sessionId": SESSION,
                    "toolCall": {"toolCallId": "c-exec"},
                    "options": [
                        {"optionId": "always", "name": "Always", "kind": "allow_always"},
                        {"optionId": "once", "name": "Once", "kind": "allow_once"}
                    ]
                }),
            )
            .await;
        assert_eq!(
            perm_once["result"],
            json!({"outcome": {"outcome": "selected", "optionId": "once"}})
        );

        let perm_always = acp
            .request_client(
                "session/request_permission",
                json!({
                    "sessionId": SESSION,
                    "toolCall": {"toolCallId": "c-exec"},
                    "options": [
                        {"optionId": "always", "name": "Always", "kind": "allow_always"},
                        {"optionId": "deny", "name": "Deny", "kind": "reject_once"}
                    ]
                }),
            )
            .await;
        assert_eq!(
            perm_always["result"],
            json!({"outcome": {"outcome": "cancelled"}})
        );

        let perm_reject_only = acp
            .request_client(
                "session/request_permission",
                json!({
                    "sessionId": SESSION,
                    "toolCall": {"toolCallId": "c-exec"},
                    "options": [{"optionId": "deny", "name": "Deny", "kind": "reject_once"}]
                }),
            )
            .await;
        assert_eq!(
            perm_reject_only["result"],
            json!({"outcome": {"outcome": "cancelled"}})
        );

        for unsupported in ["fs/read_text_file", "fs/write_text_file", "terminal/create"] {
            let reply = acp.request_client(unsupported, json!({})).await;
            assert_eq!(reply["error"]["code"], NO_METHOD, "{unsupported}: {reply}");
        }

        acp.update(json!({
            "sessionUpdate": "user_message_chunk",
            "content": {"type": "text", "text": "echoed user prompt"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{"name": "help", "description": "Help"}]
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "current_mode_update",
            "currentModeId": "code"
        }))
        .await;

        acp.update(json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Checking files\n"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "session_info_update",
            "title": "Audit ACP"
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "plan",
            "entries": [
                {"content": "Read code", "status": "completed"},
                {"content": "Edit code", "status": "in_progress"},
                {"content": "Run tests", "status": "pending"}
            ]
        }))
        .await;

        let calls = [
            (
                "c-read",
                "read",
                "Read",
                json!({"locations": [{"path": "/work/repo/src/lib.rs"}]}),
            ),
            (
                "c-edit",
                "edit",
                "Edit",
                json!({"content": [{"type": "diff", "path": "/work/repo/src/lib.rs", "oldText": "a\nb\n", "newText": "a\nc\nd\n"}]}),
            ),
            (
                "c-del",
                "delete",
                "Delete",
                json!({"locations": [{"path": "/work/repo/old.rs"}]}),
            ),
            (
                "c-move",
                "move",
                "Move",
                json!({"locations": [{"path": "/work/repo/moved.rs"}]}),
            ),
            ("c-search", "search", "grep foo", json!({})),
            ("c-fetch", "fetch", "GET https://acme.dev", json!({})),
            (
                "c-exec",
                "execute",
                "Run",
                json!({"rawInput": {"command": "cargo test"}, "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]}),
            ),
            ("c-think", "think", "Reflect", json!({})),
            ("c-mode", "switch_mode", "Plan mode", json!({})),
            ("c-other", "other", "Custom tool", json!({})),
        ];
        for (id, kind, title, extra) in calls {
            let mut start_call = json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "kind": kind,
                "title": title,
                "status": "in_progress"
            });
            start_call
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            acp.update(start_call).await;
            acp.update(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": if id == "c-other" { "failed" } else { "completed" }
            }))
            .await;
        }

        acp.update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c-dangling",
            "kind": "execute",
            "title": "Hung command",
            "status": "in_progress"
        }))
        .await;

        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": "msg-1",
            "content": {"type": "text", "text": "First "}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": "msg-1",
            "content": {"type": "text", "text": "part"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": "msg-2",
            "content": {"type": "text", "text": "Second part"}
        }))
        .await;
        acp.update(json!({"sessionUpdate": "usage_update", "used": 100, "size": 1000}))
            .await;

        acp.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        acp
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
            "content": [{"type": "text", "text": "Audit"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");

    let events = collect_until_turn_ended(&mut host_in).await;

    assert!(
        events
            .iter()
            .any(|(m, p)| m == "named" && p["title"] == "Audit ACP")
    );
    assert!(events.iter().any(|(m, _)| m == "thinking" || m == "thinks"));
    assert!(events.iter().any(|(m, _)| m == "used"));
    let context = (
        "context_used".to_owned(),
        json!({"tokens": 100, "window": 1000, "model": "acme-1"}),
    );
    assert!(events.contains(&context));
    assert!(
        !events
            .iter()
            .any(|(_, p)| p.to_string().contains("echoed user prompt"))
    );

    let plan: Vec<meh_proto::event::PlanItem> = events
        .iter()
        .find_map(|(m, p)| {
            (m == "plan").then(|| serde_json::from_value(p["items"].clone()).unwrap())
        })
        .unwrap();
    assert_eq!(plan.len(), 3);
    assert_eq!(plan[0].status, PlanStatus::Done);
    assert_eq!(plan[1].status, PlanStatus::Doing);
    assert_eq!(plan[2].status, PlanStatus::Pending);

    let wrote: Vec<String> = events
        .iter()
        .filter(|(m, _)| m == "wrote")
        .map(|(_, p)| p["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(wrote, ["First part", "Second part"]);

    let steps: Vec<wire::Step> = events
        .iter()
        .filter(|(m, _)| m == "step")
        .map(|(_, p)| serde_json::from_value(p.clone()).unwrap())
        .collect();
    let step_done = |id: &str| {
        steps
            .iter()
            .rev()
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("missing step {id}"))
    };
    assert_eq!(step_done("c-read").kind, StepKind::Read);
    assert_eq!(step_done("c-read").subject, "src/lib.rs");
    assert_eq!(step_done("c-edit").kind, StepKind::Edit);
    assert_eq!(step_done("c-edit").files[0].added, 2);
    assert_eq!(step_done("c-edit").files[0].removed, 1);
    assert_eq!(step_done("c-del").kind, StepKind::Edit);
    assert_eq!(step_done("c-move").kind, StepKind::Edit);
    assert_eq!(step_done("c-search").kind, StepKind::Search);
    assert_eq!(step_done("c-fetch").kind, StepKind::Search);
    assert_eq!(step_done("c-exec").kind, StepKind::Run);
    assert_eq!(step_done("c-exec").subject, "cargo test");
    assert_eq!(step_done("c-think").kind, StepKind::Other);
    assert_eq!(step_done("c-mode").kind, StepKind::Other);
    assert_eq!(step_done("c-other").status, StepStatus::Failed);
    assert_eq!(step_done("c-dangling").status, StepStatus::Failed);

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_auto_approve_false_cancels_permission_requests() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::with_auth(vec![(acp_cr, acp_cw)], None, false);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        let reply = acp
            .request_client(
                "session/request_permission",
                json!({
                    "sessionId": SESSION,
                    "options": [{"optionId": "once", "name": "Once", "kind": "allow_once"}]
                }),
            )
            .await;
        assert_eq!(
            reply["result"],
            json!({"outcome": {"outcome": "cancelled"}})
        );
        acp.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        acp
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
            "content": [{"type": "text", "text": "Hi"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let _ = collect_until_turn_ended(&mut host_in).await;

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_grouped_config_options_and_legacy_models_upgrade_mid_session() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_probe(adapter, bridge_r, bridge_w));

    let (host_peer, _host_in) = rpc::connect(host_r, host_w, None);
    host_peer
        .request(
            wire::OPEN,
            json!({"protocol": 2, "program": "/bin/spec-acp", "keeps_in": "/tmp/kept"}),
        )
        .await
        .unwrap();

    let grouped = json!([{
        "id": "model",
        "category": "model",
        "currentValue": "g-1",
        "options": [
            {
                "group": "fast",
                "name": "Fast",
                "options": [{"value": "g-1", "name": "G 1"}]
            },
            {
                "group": "deep",
                "name": "Deep",
                "options": [{"value": "g-2", "name": "G 2"}]
            }
        ]
    }]);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": grouped}),
        )
        .await;
        let probe_g2 = acp.hears("session/set_config_option").await;
        assert_eq!(probe_g2["params"]["configId"], "model");
        assert_eq!(probe_g2["params"]["value"], "g-2");
        acp.answer(&probe_g2, json!({"configOptions": grouped}))
            .await;
    });
    let listed: wire::Models = serde_json::from_value(
        meh_testing::soon(host_peer.request(wire::MODELS, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        listed
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["g-1", "g-2"]
    );
    meh_testing::soon(acp_task).await.unwrap();
    drop(host_peer);
    meh_testing::soon(bridge).await.unwrap();

    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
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
                "models": {
                    "currentModelId": "legacy-default",
                    "availableModels": [
                        {"modelId": "legacy-default", "name": "Default"},
                        {"modelId": "acme-1", "name": "Acme 1"},
                        {"modelId": "acme-2", "name": "Acme 2"}
                    ]
                }
            }),
        )
        .await;
        let set_model = acp.hears("session/set_model").await;
        assert_eq!(set_model["params"]["modelId"], "acme-1");
        acp.answer(&set_model, json!({})).await;

        let set_model2 = acp.hears("session/set_model").await;
        assert_eq!(set_model2["params"]["modelId"], "acme-2");
        acp.answer(&set_model2, json!({})).await;

        let p1 = acp.hears("session/prompt").await;
        acp.update(json!({
            "sessionUpdate": "config_option_update",
            "configOptions": config_opts("acme-2", "high")
        }))
        .await;
        acp.answer(&p1, json!({"stopReason": "end_turn"})).await;

        let set_cfg = acp.hears("session/set_config_option").await;
        assert_eq!(set_cfg["params"]["configId"], "model");
        assert_eq!(set_cfg["params"]["value"], "acme-1");
        acp.answer(
            &set_cfg,
            json!({"configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let p2 = acp.hears("session/prompt").await;
        acp.answer(&p2, json!({"stopReason": "end_turn"})).await;
        acp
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
            "content": [{"type": "text", "text": "First"}],
            "choice": {"model": "acme-2"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let _ = collect_until_turn_ended(&mut host_in).await;

    meh_testing::soon(host_peer.request(
        wire::SAY,
        json!({
            "message": "m2",
            "content": [{"type": "text", "text": "Second"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let _ = collect_until_turn_ended(&mut host_in).await;

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn acp_auth_status_variants_and_local_way_env_preservation() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {"auth": {"status": {}}}
            }),
        )
        .await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;

        let s1 = acp.hears("auth/status").await;
        acp.answer(&s1, json!({"authenticated": true})).await;
        let s2 = acp.hears("auth/status").await;
        acp.answer(&s2, json!({"authenticated": false})).await;
        let s3 = acp.hears("auth/status").await;
        acp.answer(&s3, json!({"status": "authenticated"})).await;
        let s4 = acp.hears("auth/status").await;
        acp.answer(&s4, json!({"status": "signed_out"})).await;
        let s5 = acp.hears("auth/status").await;
        acp.refuse(&s5, SIGN_IN_NEEDED, "signed out").await;
        acp
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");

    for expected in [true, false, true, false, false] {
        let is_in: wire::IsIn = serde_json::from_value(
            meh_testing::soon(host_peer.request(wire::WHO, json!({})))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(is_in.who.is_some(), expected);
    }

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();

    let dir = meh_testing::TestDir::new();
    let adapter = DeclarativeAdapter::new(DeclarativeConfig {
        name: "Acme".to_owned(),
        args: vec![
            "-c".to_owned(),
            "printf 'USER=%s|HOME=%s' \"${USER:-}\" \"${HOME:-}\"".to_owned(),
        ],
        env: BTreeMap::new(),
        clear_env: vec!["USER".to_owned(), "HOME".to_owned()],
        home_env: None,
        seed_files: BTreeMap::new(),
        watched_files: vec![],
        local_ways: vec!["USER".to_owned()],
    });
    let start = wire::Start {
        protocol: 2,
        program: PathBuf::from("/bin/sh"),
        folder: dir.to_path_buf(),
        keeps_in: dir.to_path_buf(),
        session: None,
        choice: wire::Choice {
            model: "acme-1".to_owned(),
            effort: None,
        },
        provider: None,
        pays: Some(wire::Pays::Local {
            way: Some("USER".to_owned()),
            on_a_plan: false,
        }),
        servers: vec![],
        skills: vec![],
        title: None,
        before: None,
    };
    let mut spawned = adapter.spawn_session(&start).await.unwrap();
    let mut out = String::new();
    spawned.reader.read_to_string(&mut out).await.unwrap();
    if let Some(close) = spawned.closer.take() {
        close().await;
    }
    let expected_user = std::env::var("USER").unwrap_or_default();
    assert_eq!(out, format!("USER={expected_user}|HOME="));
}

#[tokio::test]
async fn acp_compaction_updates_emit_once_and_summary_chunks_are_ignored() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        let compaction = |id: &str, status: &str| {
            json!({
                "sessionUpdate": "compaction_update",
                "compactionId": id,
                "status": status
            })
        };
        acp.update(compaction("c1", "in_progress")).await;
        acp.update(json!({
            "sessionUpdate": "compaction_summary_chunk",
            "content": {"type": "text", "text": "short summary"}
        }))
        .await;
        acp.update(compaction("c1", "completed")).await;
        acp.update(compaction("c1", "completed")).await;
        acp.update(compaction("c2", "in_progress")).await;
        acp.update(compaction("c2", "failed")).await;
        acp.update(compaction("c2", "completed")).await;
        acp.update(compaction("c3", "in_progress")).await;
        acp.update(compaction("c3", "cancelled")).await;
        acp.update(compaction("c3", "completed")).await;
        acp.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        acp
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
            "content": [{"type": "text", "text": "Compact"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let events = collect_until_turn_ended(&mut host_in).await;
    assert_eq!(
        events.iter().filter(|(m, _)| m == "compacted").count(),
        1,
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|(_, p)| p.to_string().contains("short summary"))
    );

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn usage_update_between_same_message_chunks_keeps_one_message_and_normalizes_size() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": "m",
            "content": {"type": "text", "text": "Hello "}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "usage_update",
            "used": 5,
            "size": 100
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": "m",
            "content": {"type": "text", "text": "world"}
        }))
        .await;
        acp.update(json!({
            "sessionUpdate": "usage_update",
            "used": 6,
            "size": 0
        }))
        .await;
        acp.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        acp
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
            "content": [{"type": "text", "text": "Say hi"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let events = collect_until_turn_ended(&mut host_in).await;
    let wrote: Vec<_> = events
        .iter()
        .filter(|(m, _)| m == "wrote")
        .map(|(_, p)| p["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(wrote, ["Hello world"]);
    let context: Vec<_> = events
        .iter()
        .filter_map(|(m, p)| (m == "context_used").then_some(p.clone()))
        .collect();
    assert_eq!(
        context,
        [
            json!({"tokens": 5, "window": 100, "model": "acme-1"}),
            json!({"tokens": 6, "model": "acme-1"})
        ]
    );

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn bridge_resets_usage_layout_when_the_model_changes() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        acp.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 100,
                    "outputTokens": 20,
                    "cachedReadTokens": 60,
                    "totalTokens": 180
                }
            }),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        acp.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 100,
                    "outputTokens": 20,
                    "cachedReadTokens": 60
                }
            }),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        acp.update(json!({
            "sessionUpdate": "config_option_update",
            "configOptions": config_opts("acme-2", "high")
        }))
        .await;
        acp.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 100,
                    "outputTokens": 20,
                    "cachedReadTokens": 60
                }
            }),
        )
        .await;
        acp
    });

    meh_testing::soon(host_peer.request(wire::START, start_params(None)))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");
    let mut inputs = vec![];
    for say_model in ["acme-1", "acme-1", ""] {
        meh_testing::soon(host_peer.request(
            wire::SAY,
            json!({
                "message": "m1",
                "content": [{"type": "text", "text": "Hi"}],
                "choice": {"model": say_model, "effort": "high"}
            }),
        ))
        .await
        .unwrap();
        let (began, _) = next_notification(&mut host_in).await;
        assert_eq!(began, "turn_began");
        let events = collect_until_turn_ended(&mut host_in).await;
        let ended = events
            .iter()
            .find_map(|(m, p)| (m == "turn_ended").then_some(p))
            .unwrap();
        inputs.push(ended["used"]["input"].as_u64().unwrap());
    }
    assert_eq!(inputs, [100, 100, 40]);

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn resumed_usage_update_cost_starts_from_the_before_baseline() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({
                "protocolVersion": 1,
                "agentCapabilities": {"sessionCapabilities": {"resume": {}}}
            }),
        )
        .await;
        let resume = acp.hears("session/resume").await;
        acp.answer(
            &resume,
            json!({"configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        acp.update(json!({
            "sessionUpdate": "usage_update",
            "used": 10,
            "size": 100,
            "cost": {"amount": 0.015, "currency": "USD"}
        }))
        .await;
        acp.answer(&prompt, json!({"stopReason": "end_turn"})).await;
        acp
    });

    let mut start = start_params(Some(SESSION));
    start["before"] = json!({
        "used": {"input": 0, "output": 0, "cache_read": 0, "cache_write": 0, "cost_micros": 10000},
        "plans_nothing": false
    });
    meh_testing::soon(host_peer.request(wire::START, start))
        .await
        .unwrap();
    let (rests, _) = next_notification(&mut host_in).await;
    assert_eq!(rests, "rests");
    meh_testing::soon(host_peer.request(
        wire::SAY,
        json!({
            "message": "m1",
            "content": [{"type": "text", "text": "Hi"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let events = collect_until_turn_ended(&mut host_in).await;
    let ended = events
        .iter()
        .find_map(|(m, p)| (m == "turn_ended").then_some(p))
        .unwrap();
    assert_eq!(ended["used"]["cost_micros"], 5_000);

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}

#[tokio::test]
async fn json_rpc_refusal_after_an_accepted_reply_keeps_the_turn_usage() {
    let ((host_r, host_w), (bridge_r, bridge_w)) = pipe_pair();
    let ((acp_cr, acp_cw), (acp_sr, acp_sw)) = pipe_pair();
    let adapter = SpecAdapter::new(vec![(acp_cr, acp_cw)]);
    let bridge = tokio::spawn(run_session(adapter, bridge_r, bridge_w));

    let (host_peer, mut host_in) = rpc::connect(host_r, host_w, None);
    let mut acp = FakeAcp::new(acp_sr, acp_sw);
    let acp_task = tokio::spawn(async move {
        let init = acp.hears("initialize").await;
        acp.answer(&init, json!({"protocolVersion": 1})).await;
        let new = acp.hears("session/new").await;
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": config_opts("acme-1", "high")}),
        )
        .await;
        let prompt = acp.hears("session/prompt").await;
        acp.answer(
            &prompt,
            json!({
                "stopReason": "end_turn",
                "usage": {"inputTokens": 11, "outputTokens": 4}
            }),
        )
        .await;
        acp.refuse(&prompt, INTERNAL, "late refusal").await;
        acp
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
            "content": [{"type": "text", "text": "Hi"}],
            "choice": {"model": "acme-1", "effort": "high"}
        }),
    ))
    .await
    .unwrap();
    let (began, _) = next_notification(&mut host_in).await;
    assert_eq!(began, "turn_began");
    let events = collect_until_turn_ended(&mut host_in).await;
    let ended = events
        .iter()
        .find_map(|(m, p)| (m == "turn_ended").then_some(p))
        .unwrap();
    assert_eq!(ended["used"]["input"], 11);
    assert_eq!(ended["used"]["output"], 4);

    drop(host_peer);
    drop(meh_testing::soon(acp_task).await.unwrap());
    meh_testing::soon(bridge).await.unwrap();
}
