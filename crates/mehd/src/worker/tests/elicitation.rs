use super::*;
use meh_daemon_common::mcp::{Client, Elicitation, Era, Hidden, Place, Start};
use meh_link::api::gateway_rpc::Elicit;
use serde_json::{Value, json};

fn single(thread: ThreadId, call: QuestionId) -> Elicit {
    let params = json!({"message":"Continue?", "requestedSchema":{
        "type":"object", "properties":{"ok":{"type":"boolean"}}, "required":["ok"]
    }});
    Elicit {
        sequence: None,
        thread,
        call,
        params,
    }
}

impl Bench {
    async fn field(&mut self) -> QuestionId {
        self.until(|kind| matches!(kind, EventKind::Asked { blocks: true, .. }))
            .await
            .question
            .unwrap()
    }

    async fn submit(&self, thread: ThreadId, question: QuestionId, answer: &str) -> Result<()> {
        self.worker
            .answer(thread, question, answer.into(), DeviceId::made_at(2), None)
            .await
    }

    fn form(&self, request: Elicit) -> tokio::task::JoinHandle<Value> {
        let worker = self.worker.clone();
        tokio::spawn(async move { worker.elicit(request).await })
    }
}

#[tokio::test]
async fn stdio_elicitation_validates_in_order_and_dismissal_discards_partial_content() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let place = Place::Program(Start {
        name: "form".into(),
        command: "sh".into(),
        args: vec![
            "-c".into(),
            meh_daemon_common::mcp::TEST_MCP_SERVER_SCRIPT.into(),
            "sh".into(),
            "old".into(),
            "heard".into(),
        ],
        folder: bench.dir.to_path_buf(),
        environment: Default::default(),
        opens: None,
        run: Default::default(),
    });
    let client = Client::connect(&place, Hidden::default(), Some(Era::Handshake))
        .await
        .unwrap();
    for (name, dismiss) in [("confirm", false), ("form", false), ("form", true)] {
        let active = bench.worker.connector_call(thread);
        let call = active.id;
        let worker = bench.worker.clone();
        let handler = Elicitation::new(move |params| {
            let worker = worker.clone();
            async move {
                worker
                    .elicit(Elicit {
                        sequence: None,
                        thread,
                        call,
                        params,
                    })
                    .await
            }
        });
        let ask = client.request_with("tools/call", json!({"name":name}), handler);
        let answer = async {
            let first = bench.field().await;
            if name == "confirm" {
                bench.submit(thread, first, "yes").await.unwrap();
                return;
            }
            bench.submit(thread, first, "1").await.unwrap();
            let again = bench.field().await;
            assert_ne!(first, again);
            assert!(
                bench
                    .worker
                    .asks(thread)
                    .unwrap()
                    .unwrap()
                    .question
                    .contains("answer must be")
            );
            bench.submit(thread, first, "1").await.unwrap();
            assert!(bench.submit(thread, first, "8").await.is_err());
            bench.submit(thread, again, "3").await.unwrap();
            let second = bench.field().await;
            if dismiss {
                bench.worker.dismiss_question(thread, second).await.unwrap();
            } else {
                bench.submit(thread, second, "Skip").await.unwrap();
            }
        };
        let (result, ()) = meh_testing::soon(async { tokio::join!(ask, answer) }).await;
        let expected = if name == "confirm" {
            json!({"action":"accept","content":{"ok":true}})
        } else if dismiss {
            json!({"action":"decline"})
        } else {
            json!({"action":"accept","content":{"q1":3}})
        };
        assert_eq!(result.unwrap()["reply"]["result"], expected);
        assert_eq!(bench.waiting(thread), 0);
        assert_eq!(bench.worker.local(thread).unwrap().elicitation, None);
    }
    assert_eq!(bench.fake.heard(), ["send one"]);
    client.end().await;
    bench.finish().await;
    bench.lose_the_session();
    bench.say_as_a_person(thread, "again").await;
    bench.started().await;
    bench.started_over().await;
    assert!(!so_far(bench.fake.heard().last().unwrap()).contains("The person answered"));
}

#[tokio::test]
async fn a_native_form_refusal_never_replays_an_answer_as_chat() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let id = QuestionId::made_at(1);
    let event = EventKind::Asked {
        id,
        question: "Draft?".into(),
        choices: vec![],
        pick: None,
        blocks: true,
        offer: None,
    };
    bench.fake.numbered(DurableOutput::Event(event), true);
    assert_eq!(bench.field().await, id);
    bench.fake.0.lock().unwrap().wont_answer = Some(NotSent::Refused("gone".into()));
    assert!(bench.submit(thread, id, "private draft").await.is_err());
    assert!(bench.submit(thread, id, "private draft").await.is_err());
    assert_eq!(bench.worker.summary(thread).unwrap().question, None);
    bench.fake.durable(DurableOutput::Dropped(id.to_string()));
    bench.finish().await;
    assert_eq!(bench.waiting(thread), 0);
    bench.lose_the_session();
    bench.say_as_a_person(thread, "again").await;
    bench.started().await;
    bench.started_over().await;
    assert!(!bench.fake.heard().last().unwrap().contains("private draft"));
}

#[tokio::test]
async fn an_out_of_order_withdrawal_only_cancels_its_own_form() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let call = bench.worker.connector_call(thread);
    let cancel = meh_link::api::gateway_rpc::CancelElicitation {
        thread,
        call: call.id,
        sequence: 1,
    };
    bench.worker.cancel_elicitation(cancel.clone());
    let mut request = single(thread, call.id);
    request.sequence = Some(1);
    assert_eq!(
        bench.worker.elicit(request.clone()).await,
        json!({"action":"cancel"})
    );
    request.sequence = Some(2);
    let pending = bench.form(request);
    let id = bench.field().await;
    bench.worker.cancel_elicitation(cancel);
    bench.submit(thread, id, "yes").await.unwrap();
    assert_eq!(pending.await.unwrap()["action"], "accept");
}

#[tokio::test]
async fn stopping_before_the_prompt_aborts_the_call() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let mut call = bench.worker.connector_call(thread);
    bench.worker.stop_turn(thread).await.unwrap();
    meh_testing::soon(call.cancelled()).await;
    assert_eq!(
        bench.worker.elicit(single(thread, call.id)).await,
        json!({"action":"cancel"})
    );
}

#[tokio::test]
async fn a_native_question_preempts_a_form_and_stale_answers_cannot_reach_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let call = bench.worker.connector_call(thread);
    let response = bench.form(single(thread, call.id));
    let old = bench.field().await;
    let native = QuestionId::made_at(1);
    bench.fake.say(EventKind::Asked {
        id: native,
        question: "Native?".into(),
        choices: vec![],
        pick: None,
        blocks: true,
        offer: None,
    });
    assert_eq!(bench.field().await, native);
    bench.submit(thread, native, "native answer").await.unwrap();
    let current = bench.field().await;
    assert_ne!(current, old);
    bench.worker.dismiss_question(thread, old).await.unwrap();
    assert!(bench.submit(thread, old, "no").await.is_err());
    bench.submit(thread, current, "yes").await.unwrap();
    assert_eq!(
        response.await.unwrap(),
        json!({"action":"accept","content":{"ok":true}})
    );
    assert_eq!(bench.fake.heard().last().unwrap(), "answer native answer");
}

#[tokio::test]
async fn withdrawing_a_native_question_allows_a_waiting_form_to_resume() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let native = QuestionId::made_at(1);
    bench.fake.say(EventKind::Asked {
        id: native,
        question: "Native?".into(),
        choices: vec![],
        pick: None,
        blocks: true,
        offer: None,
    });
    assert_eq!(bench.field().await, native);
    let call = bench.worker.connector_call(thread);
    let response = bench.form(single(thread, call.id));
    bench.fake.say(EventKind::QuestionWithdrawn {
        id: native,
        question: String::new(),
        dismissed: false,
    });
    let current = bench.field().await;
    assert_ne!(current, native);
    bench
        .worker
        .dismiss_question(thread, current)
        .await
        .unwrap();
    assert_eq!(response.await.unwrap(), json!({"action":"decline"}));
    assert_eq!(bench.waiting(thread), 0);
}

#[tokio::test]
async fn dropping_and_stopping_connector_calls_withdraws_only_their_questions() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let first = bench.worker.connector_call(thread);
    let waiting = bench.form(single(thread, first.id));
    let old = bench.field().await;
    let mut second = bench.worker.connector_call(thread);
    let next = bench.form(single(thread, second.id));
    drop(first);
    assert_eq!(waiting.await.unwrap(), json!({"action":"cancel"}));
    assert_ne!(bench.field().await, old);
    bench.worker.stop_turn(thread).await.unwrap();
    meh_testing::soon(second.cancelled()).await;
    assert_eq!(next.await.unwrap(), json!({"action":"cancel"}));
    assert_eq!(bench.worker.summary(thread).unwrap().question, None);
    assert_eq!(bench.waiting(thread), 0);
}

#[tokio::test]
async fn a_failed_interrupt_cannot_restore_a_cancelled_form() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let call = bench.worker.connector_call(thread);
    let pending = bench.form(single(thread, call.id));
    let id = bench.field().await;
    bench.fake.0.lock().unwrap().fails_to_stop = true;
    assert!(bench.worker.stop_turn(thread).await.is_err());
    assert_eq!(pending.await.unwrap(), json!({"action":"cancel"}));
    assert_eq!(bench.worker.local(thread).unwrap().elicitation, None);
    assert_eq!(bench.worker.summary(thread).unwrap().question, None);
    assert!(bench.submit(thread, id, "yes").await.is_err());
}

#[tokio::test]
async fn a_restarted_worker_withdraws_orphaned_elicitation_without_replaying_the_call() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let call = bench.worker.connector_call(thread);
    let pending = bench.form(single(thread, call.id));
    let id = bench.field().await;
    bench.restart();
    bench.started().await;
    assert_eq!(bench.worker.summary(thread).unwrap().question, None);
    assert_eq!(bench.worker.local(thread).unwrap().elicitation, None);
    assert!(bench.submit(thread, id, "yes").await.is_err());
    assert_eq!(
        bench.worker.elicit(single(thread, call.id)).await,
        json!({"action":"cancel"})
    );
    drop(call);
    assert_eq!(pending.await.unwrap(), json!({"action":"cancel"}));
}
