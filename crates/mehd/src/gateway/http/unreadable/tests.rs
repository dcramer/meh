use super::*;
use crate::gateway::{
    GatewayError,
    bench::{Bench, Worker, summary},
};
use meh_link::api::{What, WorkerInfo, order::Trail};
use meh_proto::id::{ProfileId, ProjectId, ThreadId};
use serde_json::json;
use std::time::Duration;

struct Office {
    bench: Bench,
    worker: Worker,
    thread: ThreadId,
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let worker = Worker::joins(&bench.gateway, 2);
        let (project, its) = (ProjectId::made_at(1), summary(ProfileId::made_at(1)));
        let thread = ThreadId::made_at(1);
        let hello = Report::Hello {
            parts: 0,
            info: WorkerInfo {
                online: true,
                machine: Some("tower".into()),
                ..WorkerInfo::default()
            },
            threads: [(thread, (project, its))].into(),
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
        };
        worker.reports(&bench.gateway, hello);
        Self {
            bench,
            worker,
            thread,
        }
    }

    fn says(&self, link: u64, said: Vec<Value>) -> bool {
        self.bench
            .gateway
            .hears(self.worker.id, link, said)
            .unwrap()
    }
}

#[tokio::test]
async fn a_question_that_cant_be_read_is_answered_and_what_can_is_taken() {
    let mut office = Office::new();
    let gone = json!({"report": "thread_gone", "thread": office.thread});
    let asks = json!({"report": "ask", "ask": 7, "what": {"ask": "from_long_ago"}});
    assert!(office.says(office.worker.link, vec![asks.clone(), gone]));
    let left = office.bench.gateway.index().threads;
    assert!(left.is_empty(), "{left:?}");
    let answered = |what: &What| match what {
        What::Answered(order::Answered { ask: 7, result }) => {
            result.as_ref().unwrap_err().kind == FailureKind::TooOld
        }
        _ => false,
    };
    office.worker.is_asked(answered).await;

    let before = office.worker.link;
    office.worker.comes_back(&office.bench.gateway);
    assert!(!office.says(before, vec![asks]));
    assert!(office.worker.wasnt_asked(answered), "that link is over");
}

#[tokio::test]
async fn whoever_asked_a_device_hears_that_its_answer_cant_be_read() {
    let mut office = Office::new();
    let (gateway, device) = (office.bench.gateway.clone(), office.worker.id);
    let what = Trail {
        thread: office.thread,
    };
    let asked = tokio::spawn(async move {
        let within = Duration::from_secs(60);
        gateway
            .ask_device(None, device, None, what.into(), within)
            .await
    });
    let order = office
        .worker
        .is_asked(|what| matches!(what, What::Trail(_)))
        .await;
    let answer = json!({"report": "answer", "order": order, "result": {"later": true}});
    assert!(office.says(office.worker.link, vec![answer]));
    let failed = meh_testing::soon(asked).await.unwrap().unwrap_err();
    let is_too_old =
        matches!(&failed, GatewayError::Worker(why) if why.kind == FailureKind::TooOld);
    assert!(is_too_old, "{failed:?}");
}

#[test]
fn a_hello_that_cant_be_read_changes_nothing_of_the_device_or_its_threads() {
    let office = Office::new();
    let before = office.bench.gateway.index();
    let mut hello = serde_json::to_value(Report::Hello {
        parts: 0,
        info: WorkerInfo::default(),
        threads: Default::default(),
        projects: Default::default(),
        profiles: Default::default(),
        there: Default::default(),
    })
    .unwrap();
    hello["threads"] = json!({office.thread.to_string(): "an older shape"});
    assert!(office.says(office.worker.link, vec![hello]));
    assert_eq!(office.bench.gateway.index(), before);
}

#[test]
fn a_profile_only_a_later_device_knows_costs_the_rest_of_its_hello_nothing() {
    let office = Office::new();
    let mut hello = serde_json::to_value(Report::Hello {
        parts: 0,
        info: WorkerInfo::default(),
        threads: Default::default(),
        projects: Default::default(),
        profiles: Default::default(),
        there: Default::default(),
    })
    .unwrap();
    hello["profiles"] = json!({
        ProfileId::made_at(2).to_string(): {"name": "a", "harness": "from_later", "account": {"type": "api_key"}},
        ProfileId::made_at(3).to_string(): {"name": "b", "harness": "codex", "account": {"type": "from_later"}},
    });
    assert!(office.says(office.worker.link, vec![hello]));
    let threads = office.bench.gateway.index().threads;
    assert!(threads.is_empty(), "it has none any more: {threads:?}");
}

#[test]
fn why_it_cant_be_read_never_says_what_was_said() {
    let why = |said: Value| {
        let error = Report::deserialize(&said).unwrap_err();
        let its = Unreadable::new(&said, &error);
        (its.kind, its.why)
    };
    let thread = ThreadId::made_at(1);
    let (kind, wrong) = why(json!({"report": "thread_gone", "thread": 5}));
    assert_eq!(kind, "thread_gone");
    assert!(wrong.starts_with("invalid type"), "{wrong}");
    let (_, lacks) = why(json!({"report": "trail", "thread": thread}));
    assert_eq!(lacks, "missing field `trail`");
    for said in [
        json!({"report": "quota", "profile": "hush", "readings": []}),
        json!({"report": "thread", "thread": thread, "project": "hush", "summary": "hush"}),
        json!({"report": "terminal", "terminal": ["hush"], "chunk": "hush"}),
    ] {
        let (_, why) = why(said);
        assert!(!why.contains("hush"), "{why}");
    }
}
