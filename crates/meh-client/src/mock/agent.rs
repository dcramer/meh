use super::{Mock, Pacing};
use meh_link::api::Why;
use meh_proto::{
    content::Block,
    event::{
        Checks, EventKind, FileChange, PrState, PrStatus, PullRequest, SecretRequest, Step,
        StepKind, StepStatus, TurnEnd, Usage,
    },
    id::{MessageId, QuestionId, SecretRequestId, ThreadId},
    pr::{PrCard, PrId, Size as PrSize},
};
use std::time::Duration;

const STEP_PAUSE: Duration = Duration::from_millis(320);

pub fn respond_to_prompt(mock: Mock, thread: ThreadId, prompt: String) {
    let pacing = mock.pacing();
    let lower = prompt.to_ascii_lowercase();
    tokio::spawn(async move {
        pause(pacing, STEP_PAUSE).await;
        mock.append_event(thread, EventKind::TurnStarted);

        if lower.contains("fail") {
            let step_id = format!("step-{}", mock.next_tick());
            mock.append_event(
                thread,
                EventKind::Step(Step {
                    id: step_id.clone(),
                    kind: StepKind::Run,
                    subject: "cargo test".into(),
                    status: StepStatus::Running,
                    files: vec![],
                    result: vec![],
                    helper: None,
                    tool: None,
                    brief: None,
                    about: None,
                    mcp: None,
                }),
            );
            pause(pacing, STEP_PAUSE).await;
            mock.append_event(
                thread,
                EventKind::Step(Step {
                    id: step_id,
                    kind: StepKind::Run,
                    subject: "cargo test".into(),
                    status: StepStatus::Failed,
                    files: vec![],
                    result: vec![Block::text("test failed: expected 4, got 5")],
                    helper: None,
                    tool: None,
                    brief: None,
                    about: None,
                    mcp: None,
                }),
            );
            mock.append_event(
                thread,
                EventKind::turn_finished(
                    TurnEnd::Failed {
                        error: "Tests failed in mock run".into(),
                    },
                    sample_usage(1),
                ),
            );
            mock.push_alert(thread, Why::Failed, "Tests failed in mock run");
            return;
        }

        let read_id = format!("step-{}", mock.next_tick());
        mock.append_event(
            thread,
            EventKind::Step(Step {
                id: read_id.clone(),
                kind: StepKind::Read,
                subject: "src/lib.rs".into(),
                status: StepStatus::Done,
                files: vec![],
                result: vec![],
                helper: None,
                tool: None,
                brief: None,
                about: None,
                mcp: None,
            }),
        );
        pause(pacing, STEP_PAUSE).await;

        if lower.contains("quick") {
            let id = MessageId::made_at(mock.now());
            mock.append_event(
                thread,
                EventKind::AgentMessage {
                    id,
                    content: vec![Block::text(
                        "Done — checked `src/lib.rs` and confirmed everything looks consistent.",
                    )],
                },
            );
            mock.append_event(
                thread,
                EventKind::turn_finished(TurnEnd::Finished, sample_usage(1)),
            );
            mock.push_alert(thread, Why::Finished, "Finished quick check");
            return;
        }

        if lower.contains("secret") {
            let request = SecretRequest {
                id: SecretRequestId::made_at(mock.now()),
                name: "STRIPE_TEST_KEY".into(),
                why: "The checkout tests run against Stripe's sandbox. A test key from its \
                      dashboard is enough."
                    .into(),
                minutes: SecretRequest::USUAL_MINUTES,
            };
            let needs = format!("Needs {}", request.name);
            mock.append_event(thread, EventKind::SecretAsked(request));
            mock.append_event(
                thread,
                EventKind::turn_finished(TurnEnd::Finished, sample_usage(1)),
            );
            mock.push_alert(thread, Why::NeedsYou, needs);
            return;
        }

        if lower.contains("pull") || lower.contains("pr") {
            let edit_id = format!("step-{}", mock.next_tick());
            mock.append_event(
                thread,
                EventKind::Step(Step {
                    id: edit_id,
                    kind: StepKind::Edit,
                    subject: "src/lib.rs".into(),
                    status: StepStatus::Done,
                    files: vec![FileChange {
                        path: "src/lib.rs".into(),
                        added: 24,
                        removed: 6,
                    }],
                    result: vec![],
                    helper: None,
                    tool: None,
                    brief: None,
                    about: None,
                    mcp: None,
                }),
            );
            pause(pacing, STEP_PAUSE).await;
            let number = 483 + (mock.next_tick() % 50);
            let url = format!("https://github.com/acme/calc/pull/{number}");
            if let Ok(pr_id) = PrId::new("acme/calc", number) {
                mock.set_pr(
                    pr_id,
                    PrCard {
                        number,
                        url: url.clone(),
                        title: "Apply requested changes".into(),
                        state: PrState::Open,
                        status: Some(PrStatus::Ready),
                        size: Some(PrSize {
                            files: 1,
                            added: 24,
                            removed: 6,
                        }),
                        trouble: None,
                    },
                );
            }
            mock.append_event(
                thread,
                EventKind::PrChanged {
                    pr: PullRequest {
                        node: String::new(),
                        title: "Apply requested changes".into(),
                        number,
                        url,
                        state: PrState::Open,
                        checks: Checks::Passing,
                        changes_requested: false,
                        status: PrStatus::Ready,
                    },
                    note: format!("Opened pull request #{number}"),
                },
            );
            let id = MessageId::made_at(mock.now());
            mock.append_event(
                thread,
                EventKind::AgentMessage {
                    id,
                    content: vec![Block::text(format!(
                        "Made the edit and opened pull request #{number} with passing checks."
                    ))],
                },
            );
            mock.append_event(
                thread,
                EventKind::turn_finished(TurnEnd::Finished, sample_usage(2)),
            );
            mock.push_alert(thread, Why::Finished, format!("Opened PR #{number}"));
            return;
        }

        let question_id = QuestionId::made_at(mock.now());
        mock.append_event(
            thread,
            EventKind::Asked {
                id: question_id,
                question: "Should I apply this in place or on a new branch?".into(),
                choices: vec!["Apply in place".into(), "Open a pull request".into()],
                pick: Some(0),
                blocks: true,
                offer: None,
            },
        );
        mock.push_alert(
            thread,
            Why::NeedsYou,
            "Should I apply this in place or on a new branch?",
        );
    });
}

pub fn respond_to_answer(mock: Mock, thread: ThreadId, got_it: String) {
    let pacing = mock.pacing();
    tokio::spawn(async move {
        pause(pacing, STEP_PAUSE).await;
        let step_id = format!("step-{}", mock.next_tick());
        mock.append_event(
            thread,
            EventKind::Step(Step {
                id: step_id,
                kind: StepKind::Edit,
                subject: "src/lib.rs".into(),
                status: StepStatus::Done,
                files: vec![FileChange {
                    path: "src/lib.rs".into(),
                    added: 16,
                    removed: 4,
                }],
                result: vec![],
                helper: None,
                tool: None,
                brief: None,
                about: None,
                mcp: None,
            }),
        );
        pause(pacing, STEP_PAUSE).await;
        let id = MessageId::made_at(mock.now());
        mock.append_event(
            thread,
            EventKind::AgentMessage {
                id,
                content: vec![Block::text(format!(
                    "{got_it} Applied the update and verified the test suite passes."
                ))],
            },
        );
        mock.append_event(
            thread,
            EventKind::turn_finished(TurnEnd::Finished, sample_usage(2)),
        );
        mock.push_alert(thread, Why::Finished, "Finished after your answer");
    });
}

async fn pause(pacing: Pacing, duration: Duration) {
    if pacing == Pacing::Interactive {
        tokio::time::sleep(duration).await;
    }
}

fn sample_usage(multiplier: u64) -> meh_proto::usage_totals::UsageTotals {
    Usage {
        input: 3_600 * multiplier,
        output: 820 * multiplier,
        cache_read: 14_000 * multiplier,
        cache_write: 400 * multiplier,
        cost_micros: Some(38_000 * multiplier),
    }
    .into()
}
