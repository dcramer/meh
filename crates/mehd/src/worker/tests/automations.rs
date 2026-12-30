use super::*;
use meh_harness::elicitation::decline_result;
use meh_link::api::{automations::AutomationRunContext, gateway_rpc::Elicit};
use meh_proto::{
    id::{AutomationId, AutomationRunId, QuestionId, SpaceId},
    thread::ThreadTarget,
};
use serde_json::json;

fn unattended_thread(bench: &Bench, prompt: &str) -> NewThread {
    let mut new = bench.new_thread(prompt);
    new.automation = Some(AutomationRunContext {
        automation: AutomationId::made_at(1),
        run: AutomationRunId::made_at(2),
        owner: ThreadTarget::Space(SpaceId::made_at(3)),
        unattended: true,
    });
    new
}

#[tokio::test]
async fn unattended_guards_decline_elicitation_refuse_asks_dismiss_native_and_clear_on_human_reply()
{
    let mut bench = Bench::new();
    let thread = bench
        .worker
        .create(unattended_thread(&bench, "run check"))
        .await
        .unwrap();
    bench.started().await;

    let local = bench.worker.local(thread).unwrap();
    assert!(local.unattended);
    assert!(local.turn_unattended);
    assert!(bench.worker.is_unattended(thread));

    let elicit = Elicit {
        sequence: None,
        thread,
        call: QuestionId::made_at(10),
        params: json!({
            "message": "Continue?",
            "requestedSchema": {
                "type": "object",
                "properties": {"ok": {"type": "boolean"}},
                "required": ["ok"]
            }
        }),
    };
    let reply = bench.worker.elicit(elicit).await;
    assert_eq!(reply, decline_result());

    let ask_err = bench
        .worker
        .ask_user_tool(thread, "Need info?".into(), vec![], Some(1), None)
        .await
        .unwrap_err();
    assert!(matches!(ask_err, WorkerError::Unattended), "{ask_err:?}");

    let secret_err = bench
        .worker
        .ask_secret(thread, "API_KEY".into(), "reason".into(), 10, None)
        .await
        .unwrap_err();
    assert!(
        matches!(secret_err, WorkerError::Unattended),
        "{secret_err:?}"
    );

    assert_eq!(
        bench.worker.may_offer(thread).unwrap(),
        MayOffer::NobodyAsked
    );

    let q_blocking = QuestionId::made_at(20);
    bench.fake.say(EventKind::Asked {
        id: q_blocking,
        question: "Approve?".into(),
        choices: vec!["Yes".into()],
        pick: Some(1),
        blocks: true,
        offer: None,
    });
    let q_nonblocking = QuestionId::made_at(21);
    bench.fake.say(EventKind::Asked {
        id: q_nonblocking,
        question: "Later?".into(),
        choices: vec![],
        pick: Some(1),
        blocks: false,
        offer: None,
    });
    meh_testing::until(
        async || bench.fake.heard(),
        |heard| {
            heard
                .iter()
                .any(|line| line.contains("unattended automation run"))
        },
    )
    .await;
    assert_eq!(bench.worker.summary(thread).unwrap().question, None);

    bench
        .worker
        .hear(
            thread,
            Said {
                id: Some(MessageId::made_at(30)),
                content: vec![Block::text("Human taking over")],
                device: Some(DeviceId::made_at(2)),
                from: None,
                artifact: None,
                seen: None,
                settles_new_task: false,
                reply_to: None,
            },
        )
        .await
        .unwrap();
    let mid_turn = bench.worker.local(thread).unwrap();
    assert!(!mid_turn.unattended, "human reply clears Local.unattended");
    assert!(
        mid_turn.turn_unattended,
        "in-flight scheduled turn stays unattended until TurnFinished"
    );
    assert!(bench.worker.is_unattended(thread));

    bench.fake.say(finished(TurnEnd::Finished));
    bench
        .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
        .await;
    bench
        .until(|kind| matches!(kind, EventKind::TurnStarted))
        .await;
    let next_turn = bench.worker.local(thread).unwrap();
    assert!(!next_turn.unattended);
    assert!(!next_turn.turn_unattended);
    assert!(!bench.worker.is_unattended(thread));

    bench
        .worker
        .ask_user_tool(thread, "Now interactive?".into(), vec![], Some(1), None)
        .await
        .unwrap();
}
