use super::*;
use axum::{
    body::Body,
    response::{IntoResponse, Response},
};
use meh_link::api::threads::{AnswerQuestion, DismissQuestion, StopThread};
use meh_proto::id::QuestionId;
use tokio::sync::mpsc;

#[derive(Clone, Default)]
pub(super) struct Forms {
    streams: Arc<Mutex<BTreeMap<u64, PendingCall>>>,
}

struct PendingCall {
    id: u64,
    stream: mpsc::UnboundedSender<String>,
}

struct Stream(mpsc::UnboundedReceiver<String>);

impl futures_core::Stream for Stream {
    type Item = Result<String, std::convert::Infallible>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|item| item.map(Ok))
    }
}

impl Service {
    pub(super) async fn respond(&self, headers: HeaderMap, asked: Value) -> Response {
        if asked["method"] == "initialize" {
            return (
                [("Mcp-Session-Id", "forms")],
                Json(self.answers(asked).await),
            )
                .into_response();
        }
        let message = &asked["params"]["arguments"]["form"];
        if let Some(message) = message.as_str() {
            let id = asked["id"].as_u64().unwrap();
            let (send, receive) = mpsc::unbounded_channel();
            let prompt = json!({"jsonrpc":"2.0","method":"elicitation/create","id":id,"params":{
                "mode":"form","message":format!("{message} {KEY}"),"requestedSchema":{
                    "type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"]
                }
            }});
            send.send(format!("data: {prompt}\n\n")).unwrap();
            self.forms
                .streams
                .lock()
                .unwrap()
                .insert(id, PendingCall { id, stream: send });
            return (
                [("Content-Type", "text/event-stream")],
                Body::from_stream(Stream(receive)),
            )
                .into_response();
        }
        if asked["result"].is_object() {
            assert_eq!(headers["mcp-session-id"], "forms");
            assert_eq!(headers["mcp-protocol-version"], "2025-06-18");
            assert_eq!(headers["authorization"], KEY);
            let id = asked["id"].as_u64().unwrap();
            let PendingCall { id, stream } =
                self.forms.streams.lock().unwrap().remove(&id).unwrap();
            let text = asked["result"].to_string();
            let reply =
                json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":text}]}});
            let _ = stream.send(format!("data: {reply}\n\n"));
            self.heard.lock().unwrap().push(asked);
            return StatusCode::ACCEPTED.into_response();
        }
        Json(self.answers(asked).await).into_response()
    }
}

impl Bench {
    fn prompt(
        &self,
        thread: ThreadId,
        form: &'static str,
    ) -> tokio::task::JoinHandle<Result<Value, String>> {
        let local = self.remote.local_device.clone();
        tokio::spawn(async move {
            let mut asked = call("find");
            asked["arguments"]["form"] = json!(form);
            asks(&local, thread, "tracker", "tools/call", asked).await
        })
    }

    async fn question(&self, thread: ThreadId, expected: &str) -> QuestionId {
        let worker = self.remote.local_device.worker();
        let lookup = async || worker.asks(thread).unwrap();
        let asked = meh_testing::until(lookup, Option::is_some).await.unwrap();
        assert!(asked.only_the_person);
        assert!(asked.question.contains(expected), "{}", asked.question);
        assert!(!asked.question.contains(KEY));
        asked.id
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_connector_elicitation_routes_sse_answers_dismissals_and_stops() {
    let bench = Bench::new().await;
    let remote = &bench.remote;
    let one = remote.start("wait for connector form").await;
    let two = remote.start("wait for connector form").await;
    for thread in [one, two] {
        meh_testing::until(
            async || {
                remote
                    .local_device
                    .worker()
                    .summary(thread)
                    .unwrap()
                    .now()
                    .is_in_a_turn()
            },
            |running| *running,
        )
        .await;
        bench.tools(thread, "tracker").await;
    }
    bench.calls(one, "tracker", "chart").await.unwrap();
    let local = &remote.local_device;
    let shown = local
        .worker()
        .after(one, 0, 100)
        .unwrap()
        .into_iter()
        .find(|event| matches!(event.kind, EventKind::Shown { .. }))
        .unwrap();
    let mut params = call("find");
    params["arguments"]["form"] = json!("App action");
    let app = local.mcp_proxy().handle_app_request(
        local,
        one,
        (shown.seq, 0),
        "tools/call",
        params,
        None,
    );
    let result = meh_testing::soon(Box::pin(app)).await.unwrap();
    assert_eq!(text(&result), r#"{"action":"decline"}"#);

    let first = bench.prompt(one, "Approve first?");
    let second = bench.prompt(two, "Approve second?");
    let a = bench.question(one, "Approve first?").await;
    let b = bench.question(two, "Approve second?").await;
    remote
        .app
        .ask(DismissQuestion {
            thread: two,
            question: b,
        })
        .await
        .unwrap();
    assert_eq!(
        text(&second.await.unwrap().unwrap()),
        r#"{"action":"decline"}"#
    );
    remote
        .app
        .ask(AnswerQuestion {
            thread: one,
            question: a,
            answer: "yes".into(),
        })
        .await
        .unwrap();
    let result = first.await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(text(&result)).unwrap(),
        json!({"action":"accept","content":{"ok":true}})
    );
    let continued = bench.prompt(one, "Withdraw?");
    let old = bench.question(one, "Withdraw?").await;
    {
        let mut streams = bench.service.forms.streams.lock().unwrap();
        let (id, pending) = streams.pop_first().unwrap();
        let cancel =
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}});
        let next = json!({"jsonrpc":"2.0","id":id+1000,"method":"elicitation/create","params":{
            "message":"Replacement?", "requestedSchema":{"type":"object","properties":{"ok":{"type":"boolean"}}}
        }});
        pending
            .stream
            .send(format!("data: {cancel}\n\ndata: {next}\n\n"))
            .unwrap();
        streams.insert(id + 1000, pending);
    }
    let worker = remote.local_device.worker();
    let replacement = meh_testing::until(
        async || worker.asks(one).unwrap(),
        |asked| asked.as_ref().is_some_and(|asked| asked.id != old),
    )
    .await
    .unwrap();
    assert_eq!(replacement.question, "Replacement?");
    remote
        .app
        .ask(DismissQuestion {
            thread: one,
            question: replacement.id,
        })
        .await
        .unwrap();
    assert_eq!(
        text(&continued.await.unwrap().unwrap()),
        r#"{"action":"decline"}"#
    );

    let stopped = bench.prompt(one, "Interrupt?");
    bench.question(one, "Interrupt?").await;
    remote.app.ask(StopThread { thread: one }).await.unwrap();
    assert!(meh_testing::soon(stopped).await.unwrap().is_err());
    let cancelled = async || {
        bench
            .service
            .heard
            .lock()
            .unwrap()
            .iter()
            .filter(|msg| msg["result"]["action"] == "cancel")
            .count()
    };
    meh_testing::until(cancelled, |n| *n == 1).await;
    assert!(remote.local_device.worker().asks(one).unwrap().is_none());
}
