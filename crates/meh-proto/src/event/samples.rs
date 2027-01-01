use super::{
    workflow::{AgentActivity, AgentStatus, Workflow, WorkflowAgent},
    *,
};
use crate::{
    content::{Card, Data, Drawn, File, Looks, Size, frame::Hosts},
    id::BlobId,
    step_summary::TestCounts,
};
use serde_json::json;
use std::{fmt::Debug, str::FromStr};

pub fn id<T: FromStr<Err: Debug>>(number: u8) -> T {
    format!("{number:026}").parse().unwrap()
}

pub fn every_block() -> Vec<Block> {
    let text = || String::from("text");
    let blob = Data::Blob {
        id: id::<BlobId>(1),
        bytes: 1,
        text: true,
    };
    let file = || File {
        mime: text(),
        data: Data::Text(text()),
        looks: Looks {
            size: Some(Size {
                width: 1,
                height: 1,
            }),
            thumbhash: Some(text()),
            mark: Some(text()),
        },
    };
    let card = || Card {
        name: text(),
        preview: Some(file()),
        drawn: Some(Drawn {
            uri: text(),
            file: file(),
        }),
        original: Some(file()),
    };
    let blocks = vec![
        Block::text("hi"),
        Block::Image {
            mime: text(),
            data: Data::Base64(text()),
            name: Some(text()),
            looks: Looks {
                size: Some(Size {
                    width: 1,
                    height: 2,
                }),
                thumbhash: Some(text()),
                mark: Some(text()),
            },
        },
        Block::Audio {
            mime: text(),
            data: blob,
            looks: Looks::default(),
        },
        Block::ResourceLink {
            uri: text(),
            name: text(),
            mime: Some(text()),
            bytes: Some(1),
            resource: None,
        },
        Block::Resource {
            uri: text(),
            mime: text(),
            data: Data::Text(text()),
            looks: Looks::default(),
            card: Some(card().into()),
        },
        Block::Structured {
            value: json!({ "a": 1 }),
        },
        Block::App {
            server: text(),
            leads: Some(text()),
            uri: text(),
            html: Data::Text(text()),
            domains: vec![text()],
            hosts: Some(Hosts {
                asks: vec![text()],
                loads: vec![text()],
            }),
            input: json!({ "a": 1 }),
            result: json!([1]),
            given: Some(Data::Text(text()).into()),
            card: Some(card().into()),
        },
    ];
    let mut seen = std::collections::BTreeSet::new();
    for block in &blocks {
        seen.insert(match block {
            Block::Text { .. } => 0,
            Block::Image { .. } => 1,
            Block::Audio { .. } => 2,
            Block::ResourceLink { .. } => 3,
            Block::Resource { .. } => 4,
            Block::Structured { .. } => 5,
            Block::App { .. } => 6,
        });
    }
    assert_eq!(seen.len(), 7, "a block is missing from the list");
    blocks
}

pub fn workflow() -> Workflow {
    let agent = |name: &str, status: AgentStatus| WorkflowAgent {
        id: name.into(),
        name: name.into(),
        status,
        began_ms: Some(1),
        ended_ms: status.is_over().then_some(2),
        model: Some("Opus 5.6".into()),
        prompt: Some("text".into()),
        activity: Some(AgentActivity {
            kind: StepKind::Run,
            subject: "mise lint".into(),
        }),
    };
    let answers = vec![
        agent("phones", AgentStatus::Running),
        agent("skills", AgentStatus::Failed),
        agent("lock", AgentStatus::Done),
        agent("branch", AgentStatus::Waiting),
    ];
    Workflow::new([
        ("Fix".into(), vec![agent("lock", AgentStatus::Done)]),
        ("Answer".into(), answers),
        ("Land".into(), vec![]),
    ])
}

pub fn every_live() -> Vec<Live> {
    let text = || String::from("text");
    let every = vec![
        Live::Text {
            message: id::<MessageId>(1),
            append: text(),
        },
        Live::Trouble { text: text() },
        Live::Thinking {
            summary: Some(text()),
        },
        Live::Background {
            task: text(),
            command: text(),
            output: text(),
            last_output_ms: Some(1),
        },
        Live::Workflow {
            task: text(),
            workflow: workflow(),
        },
        Live::Unknown,
    ];
    let mut seen = std::collections::BTreeSet::new();
    for live in &every {
        seen.insert(match live {
            Live::Text { .. } => 0,
            Live::Trouble { .. } => 1,
            Live::Thinking { .. } => 2,
            Live::Background { .. } => 3,
            Live::Workflow { .. } => 4,
            Live::Unknown => 5,
        });
    }
    assert_eq!(seen.len(), 6, "something live is missing from the list");
    every
}

pub fn every_kind() -> Vec<EventKind> {
    let (device, profile, thread) = (id::<DeviceId>(1), id::<ProfileId>(1), id::<ThreadId>(1));
    let (message, question) = (id::<MessageId>(1), id::<QuestionId>(1));
    let (suggestion, secret) = (id::<SuggestionId>(1), id::<SecretRequestId>(1));
    let wait = id::<WaitId>(1);
    let choice = ModelChoice {
        model: "opus".into(),
        effort: Some("high".into()),
    };
    let text = || String::from("text");
    let project = || OtherProject {
        id: id::<ProjectId>(1),
        name: text(),
    };
    let content = every_block;
    let step = Step {
        id: text(),
        kind: StepKind::Edit,
        subject: text(),
        status: StepStatus::Done,
        files: vec![FileChange {
            path: text(),
            added: 1,
            removed: 2,
        }],
        result: content(),
        helper: Some(text()),
        tool: None,
        brief: Some(StepSummary {
            exit_code: Some(1),
            tests: Some(TestCounts {
                passed: 1,
                failed: 2,
            }),
            is_gone: true,
            is_cut: true,
        }),
        about: Some("Test the cart".into()),
        mcp: Some(Box::new(StepMcp {
            source: StepMcpSource::Service {
                extension: "sentry".into(),
                installation: "inst-1".into(),
            },
            tool: "get_issue_details".into(),
            input: Some(json!({"issueId": "MEH-1"})),
        })),
    };
    let pr = PullRequest {
        node: String::new(),
        title: String::new(),
        number: 1,
        url: text(),
        state: PrState::Open,
        checks: Checks::Passing,
        changes_requested: false,
        status: PrStatus::of(PrState::Open, Checks::Passing, false),
    };
    let usage = Usage {
        input: 1,
        cost_micros: Some(2),
        ..Usage::default()
    };
    let failed = TurnEnd::Failed { error: text() };
    let kinds = vec![
        EventKind::Created {
            title: text(),
            profile,
            choice: choice.clone(),
            parent: Some(thread),
            is_sandboxed: false,
        },
        EventKind::Renamed { title: text() },
        EventKind::UserMessage {
            id: message,
            content: content(),
            device: None,
            queued: true,
            from: Some(Sender {
                thread,
                title: text(),
            }),
            artifact: None,
            reply_to: Some(ReplyTo::message(message, 1, text(), false)),
        },
        EventKind::Delivered {
            messages: vec![message],
            answers: vec![question],
        },
        EventKind::MessageEdited {
            id: message,
            content: content(),
        },
        EventKind::MessageRemoved { id: message },
        EventKind::MessageHeld {
            id: message,
            held: true,
        },
        EventKind::MessageMoved {
            id: message,
            before: Some(id::<MessageId>(2)),
        },
        EventKind::Replied {
            id: message,
            content: content(),
        },
        EventKind::Plan {
            items: vec![PlanItem {
                text: text(),
                status: PlanStatus::Doing,
            }],
        },
        EventKind::Compacted,
        EventKind::Waiting(Wait {
            id: wait,
            what: Awaited::Threads {
                threads: vec![thread],
            },
            text: text(),
            until_ms: 1,
            has_deadline: true,
            is_automatic: false,
            auto_track: Default::default(),
        }),
        EventKind::Waiting(Wait {
            id: wait,
            what: Awaited::Event {
                connector: text(),
                event: text(),
                subscription: id::<EventSubscriptionId>(3),
            },
            text: text(),
            until_ms: 1,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        }),
        EventKind::WaitOver {
            id: wait,
            end: WaitEnd::Happened,
            note: text(),
            taken: Some(TakenOutcome {
                events: vec![text()],
                omitted: 1,
                missed_since_ms: Some(1),
            }),
        },
        EventKind::TurnStarted,
        EventKind::AgentMessage {
            id: message,
            content: content(),
        },
        EventKind::Step(step),
        EventKind::Responded(Response {
            began_ms: 1,
            ended_ms: 9,
            first_chunk_ms: Some(2),
            model: Some(text()),
            usage: Some(usage),
            helper: Some(text()),
            cut_off: true,
        }),
        EventKind::ContextUsed(ContextUsed {
            tokens: 1,
            window: Some(2),
            model: Some(text()),
        }),
        EventKind::CheckedOut(CheckedOut {
            at: 1,
            commit: text(),
            branch: Some(text()),
            repository: Some(text()),
        }),
        EventKind::Blocked(Blocked {
            category: Some(text()),
            model: Some(text()),
            went_on_with: Some(text()),
        }),
        EventKind::WakeUps {
            wake_ups: vec![WakeUp {
                id: "4703b863".into(),
                text: "Look at the checks again".into(),
                at_ms: Some(9),
            }],
        },
        EventKind::Background {
            tasks: vec![BackgroundTask {
                id: text(),
                subject: text(),
                since_ms: Some(1),
                is_left: false,
                helper: Some(text()),
            }],
        },
        EventKind::Shown {
            content: content(),
            by: text(),
            title: Some(text()),
        },
        EventKind::ScreenUsed {
            by: text(),
            id: text(),
            title: text(),
            about: text(),
            content: content(),
        },
        EventKind::note(text()),
        EventKind::Note {
            text: text(),
            waits_for_you: true,
            permission: Some(NotePermission {
                id: id(9),
                end: None,
            }),
        },
        EventKind::Note {
            text: text(),
            waits_for_you: false,
            permission: Some(NotePermission {
                id: id(9),
                end: Some(PermissionEnd::Done),
            }),
        },
        EventKind::Asked {
            id: question,
            question: text(),
            choices: vec![text()],
            pick: Some(0),
            blocks: true,
            offer: Some(Offer {
                title: text(),
                prompt: text(),
                project: Some(project()),
                subthread: true,
            }),
        },
        EventKind::QuestionWithdrawn {
            id: question,
            question: text(),
            dismissed: true,
        },
        EventKind::SecretAsked(SecretRequest {
            id: secret,
            name: text(),
            why: text(),
            minutes: 1,
        }),
        EventKind::SecretGiven {
            id: secret,
            name: text(),
            device,
            path: text(),
            until_ms: 1,
        },
        EventKind::SecretDeclined {
            id: secret,
            name: text(),
            device,
        },
        EventKind::SecretWithdrawn {
            id: secret,
            name: text(),
        },
        EventKind::Suggested(Suggestion {
            id: suggestion,
            title: text(),
            why: text(),
            prompt: text(),
            project: Some(project()),
            subthread: true,
        }),
        EventKind::SuggestionOver {
            id: suggestion,
            end: SuggestionEnd::Started {
                thread,
                subthread: true,
            },
        },
        EventKind::SuggestionOver {
            id: suggestion,
            end: SuggestionEnd::Here,
        },
        EventKind::ThreadSplitOff {
            thread,
            title: text(),
            project: Some(project()),
            subthread: true,
        },
        EventKind::Answered {
            id: question,
            answer: text(),
            device,
            queued: true,
            from: None,
        },
        EventKind::Answered {
            id: question,
            answer: text(),
            device,
            queued: false,
            from: Some(Sender {
                thread,
                title: text(),
            }),
        },
        EventKind::SubthreadStarted {
            thread,
            title: text(),
            files: vec![Block::ResourceLink {
                uri: text(),
                name: text(),
                mime: None,
                bytes: Some(1),
                resource: None,
            }],
        },
        EventKind::SubthreadAdopted {
            thread,
            title: text(),
        },
        EventKind::ParentChanged {
            parent: Some(Sender {
                thread,
                title: text(),
            }),
        },
        EventKind::SubthreadFinished {
            thread,
            title: text(),
            summary: text(),
            end: SubthreadEnd::Stopped,
            waits_for_you: true,
            shown: Some(Delivered {
                at: crate::shown_item::ShownItemRef { seq: 1, index: 0 },
                title: text(),
                kind: crate::shown_item::Kind::Text,
            }),
        },
        EventKind::ThreadTold {
            thread,
            title: text(),
            message: text(),
            files: vec![Block::ResourceLink {
                uri: text(),
                name: text(),
                mime: None,
                bytes: Some(1),
                resource: None,
            }],
        },
        EventKind::ThreadRead {
            thread,
            title: text(),
        },
        EventKind::ThreadStopped {
            thread,
            title: text(),
        },
        EventKind::ModelChanged {
            choice: choice.clone(),
        },
        EventKind::HandedOff {
            from: profile,
            from_choice: choice.clone(),
            account: id::<ProfileId>(2),
            choice,
        },
        EventKind::Paused {
            window: text(),
            until_ms: 1,
            auto_resume: true,
            tries_again: true,
            cut_off: Some(CutOff::Meh),
        },
        EventKind::Resumed,
        EventKind::SignInNeeded {
            text: text(),
            told: true,
        },
        EventKind::turn_finished(failed, usage),
        EventKind::turn_finished(TurnEnd::Finished, usage),
        EventKind::PrChanged { pr, note: text() },
        EventKind::Pinned { pinned: true },
        EventKind::Unread {
            unread: true,
            because: None,
        },
        EventKind::archived(Archived::Merged),
        EventKind::Archived {
            why: Archived::ByThread,
            by: Some(Sender {
                thread,
                title: text(),
            }),
        },
        EventKind::Restored,
        EventKind::Expired,
        EventKind::MemoryChanged {
            content_hash: text(),
        },
        EventKind::Trying {
            folder: Some(text()),
            agreed: Some(text()),
        },
        EventKind::Noted {
            by: text(),
            note: serde_json::json!({"number": 12}),
        },
        EventKind::Skipped(Skipped {
            last: 1,
            steps: 1,
            failed: 1,
            files: vec![FileChange {
                path: text(),
                added: 1,
                removed: 2,
            }],
        }),
        EventKind::GoalSet {
            id: id(1),
            text: text(),
        },
        EventKind::GoalEdited {
            id: id(1),
            text: text(),
        },
        EventKind::GoalResumed { id: id(1) },
        EventKind::GoalStuck {
            id: id(1),
            why: StuckBy::Blocked,
            note: text(),
        },
        EventKind::GoalOver {
            id: id(1),
            end: GoalEnd::Met,
            note: text(),
        },
        EventKind::Unknown,
    ];
    let mut seen = std::collections::HashSet::new();
    for kind in &kinds {
        seen.insert(match kind {
            EventKind::Created { .. } => 0,
            EventKind::Renamed { .. } => 1,
            EventKind::UserMessage { .. } => 2,
            EventKind::TurnStarted => 3,
            EventKind::AgentMessage { .. } => 4,
            EventKind::Step(_) => 5,
            EventKind::Shown { .. } => 6,
            EventKind::Note { .. } => 7,
            EventKind::Asked { .. } => 8,
            EventKind::Answered { .. } => 9,
            EventKind::SubthreadStarted { .. } => 10,
            EventKind::SubthreadFinished { .. } => 11,
            EventKind::ModelChanged { .. } => 12,
            EventKind::Paused { .. } => 13,
            EventKind::Resumed => 14,
            EventKind::TurnFinished { .. } => 15,
            EventKind::PrChanged { .. } => 16,
            EventKind::Pinned { .. } => 17,
            EventKind::Unread { .. } => 31,
            EventKind::MessageMoved { .. } => 32,
            EventKind::Archived { .. } => 18,
            EventKind::Restored => 19,
            EventKind::Unknown => 20,
            EventKind::Delivered { .. } => 21,
            EventKind::MessageEdited { .. } => 22,
            EventKind::MessageRemoved { .. } => 23,
            EventKind::Replied { .. } => 24,
            EventKind::Plan { .. } => 25,
            EventKind::Compacted => 26,
            EventKind::Waiting(_) => 27,
            EventKind::WaitOver { .. } => 28,
            EventKind::SignInNeeded { .. } => 29,
            EventKind::Background { .. } => 30,
            EventKind::ThreadTold { .. } => 33,
            EventKind::ThreadRead { .. } => 34,
            EventKind::ThreadStopped { .. } => 35,
            EventKind::Suggested(_) => 36,
            EventKind::SuggestionOver { .. } => 37,
            EventKind::ThreadSplitOff { .. } => 38,
            EventKind::Skipped(_) => 39,
            EventKind::Trying { .. } => 40,
            EventKind::Noted { .. } => 41,
            EventKind::WakeUps { .. } => 42,
            EventKind::ScreenUsed { .. } => 43,
            EventKind::MessageHeld { .. } => 44,
            EventKind::Responded(_) => 45,
            EventKind::CheckedOut(_) => 46,
            EventKind::QuestionWithdrawn { .. } => 47,
            EventKind::SecretAsked(_) => 48,
            EventKind::SecretGiven { .. } => 49,
            EventKind::SecretDeclined { .. } => 50,
            EventKind::SecretWithdrawn { .. } => 51,
            EventKind::Blocked(_) => 52,
            EventKind::Expired => 53,
            EventKind::GoalSet { .. } => 54,
            EventKind::GoalEdited { .. } => 55,
            EventKind::GoalResumed { .. } => 56,
            EventKind::GoalStuck { .. } => 57,
            EventKind::GoalOver { .. } => 58,
            EventKind::SubthreadAdopted { .. } => 59,
            EventKind::ParentChanged { .. } => 60,
            EventKind::MemoryChanged { .. } => 61,
            EventKind::ContextUsed(_) => 62,
            EventKind::HandedOff { .. } => 63,
        });
    }
    assert_eq!(seen.len(), 64, "a kind is missing from the list");
    kinds
}
