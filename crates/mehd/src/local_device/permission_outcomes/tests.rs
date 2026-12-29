use super::*;
use crate::{
    local_device::{
        extensions::installed::tests::state_with_an_unchecked_extension, tests::with_a_thread,
    },
    test_worker,
};
use meh_link::{
    api::{
        GatewayEnvelope, Report, WorkerRequest, gateway_rpc,
        permissions::{PermissionAnswer, PermissionOutcome},
        thread_rpc,
    },
    shared::State,
};
use meh_proto::event::{EventKind, NotePermission, PermissionEnd};
use meh_testing::passes;
use serde_json::json;
use tokio::sync::mpsc;

fn id() -> PermissionId {
    format!("{:026}", 1).parse().unwrap()
}

fn outcome(renews_agent: bool) -> PermissionOutcome {
    PermissionOutcome {
        end: PermissionEnd::Done,
        note: "Added Toy.".into(),
        for_the_agent: "THEY SAID YES".into(),
        renews_agent,
    }
}

struct Bench {
    folder: meh_testing::TestDir,
    local_device: LocalDevice,
    thread: ThreadId,
}

impl Bench {
    async fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let thread = with_a_thread(&local_device, &folder).await;
        Self {
            folder,
            local_device,
            thread,
        }
    }

    fn follows(&self) {
        tokio::spawn(self.local_device.clone().follow_permission_outcomes());
    }

    fn notes(&self) -> Vec<Option<PermissionEnd>> {
        let log = self.local_device.worker().after(self.thread, 0, 1000);
        let notes = log
            .unwrap()
            .into_iter()
            .filter_map(|event| match event.kind {
                EventKind::Note {
                    permission: Some(NotePermission { end, .. }),
                    ..
                } => Some(end),
                _ => None,
            });
        notes.collect()
    }

    fn told(&self) -> Vec<String> {
        let worker = self.local_device.worker();
        let waiting = worker.waiting_for_an_agent(self.thread);
        waiting
            .into_iter()
            .filter(|it| it.contains("YES"))
            .collect()
    }

    async fn is_told(&self) -> String {
        let told = meh_testing::until(async || self.told(), |told| told.len() == 1).await;
        told.into_iter().next().unwrap()
    }

    async fn is_not_told(&self) {
        meh_testing::comes_to_rest().await;
        assert_eq!(self.told(), [""; 0]);
    }

    async fn hears(&self, renews_agent: bool) {
        let taken = self
            .local_device
            .take_outcome(self.thread, id(), outcome(renews_agent));
        taken.await.unwrap();
    }
}

async fn answers(
    local_device: &LocalDevice,
    reports: &mut mpsc::Receiver<Report>,
    answer: Result<serde_json::Value, RpcError>,
) {
    loop {
        let report = meh_testing::soon(reports.recv()).await.unwrap();
        if let Report::Ask { ask, what } = report {
            let WorkerRequest::Permission(asked) = what else {
                continue;
            };
            assert_eq!((&*asked.call, &*asked.change), ("call-1", "add"));
            return local_device.resolve_query(ask, Some(answer));
        }
    }
}

async fn asks(
    bench: &Bench,
    answer: Result<PermissionAnswer, RpcError>,
) -> Result<String, RpcError> {
    let (_session, mut reports) = bench.local_device.open(None).await;
    let answer = answer.map(|answer| serde_json::to_value(answer).unwrap());
    let with = json!({"name": "toy"});
    let asked = bench
        .local_device
        .ask_permission(bench.thread, "call-1", "add".into(), with);
    let (said, ()) = tokio::join!(asked, answers(&bench.local_device, &mut reports, answer));
    said
}

fn is_open() -> PermissionAnswer {
    PermissionAnswer {
        permission: Some(id()),
        note: "Add Toy?".into(),
        for_the_agent: "END YOUR TURN".into(),
        outcome: None,
    }
}

#[tokio::test]
async fn asking_writes_a_note_once_and_says_what_the_gateway_says() {
    let bench = Bench::new().await;
    for _ in 0..2 {
        assert_eq!(asks(&bench, Ok(is_open())).await.unwrap(), "END YOUR TURN");
    }
    assert_eq!(bench.notes(), [None]);
    let summary = bench.local_device.worker().summary(bench.thread).unwrap();
    assert_eq!(summary.permission, Some(id()));
}

#[tokio::test]
async fn a_request_thats_over_when_its_answer_comes_is_told_apart_from_it() {
    let bench = Bench::new().await;
    let answer = PermissionAnswer {
        outcome: Some(outcome(false)),
        ..is_open()
    };
    let said = asks(&bench, Ok(answer.clone())).await.unwrap();
    assert_eq!(said, IS_OVER_ALREADY);
    assert_eq!(bench.is_told().await, "THEY SAID YES");
    asks(&bench, Ok(answer)).await.unwrap();
    bench.hears(false).await;
    assert_eq!(bench.told().len(), 1);
    assert_eq!(bench.notes(), [Some(PermissionEnd::Done)]);
}

#[tokio::test]
async fn a_request_whose_tools_come_later_isnt_noted_as_open_once_its_over() {
    let bench = Bench::new().await;
    let answer = PermissionAnswer {
        outcome: Some(outcome(true)),
        ..is_open()
    };
    asks(&bench, Ok(answer)).await.unwrap();
    assert_eq!(bench.notes(), []);
    bench
        .local_device
        .set_state(state_with_an_unchecked_extension());
    bench.follows();
    bench.local_device.has_checked_its_extensions(None, false);
    bench.is_told().await;
    assert_eq!(bench.notes(), [Some(PermissionEnd::Done)]);
}

#[tokio::test]
async fn an_outcome_that_comes_before_the_answer_leaves_nothing_open() {
    let bench = Bench::new().await;
    bench.hears(false).await;
    asks(&bench, Ok(is_open())).await.unwrap();
    assert_eq!(bench.notes(), [Some(PermissionEnd::Done)]);
    let summary = bench.local_device.worker().summary(bench.thread).unwrap();
    assert_eq!(summary.permission, None);
}

#[tokio::test]
async fn an_older_gateway_has_to_update_first() {
    let bench = Bench::new().await;
    let older = RpcError::new(RpcErrorKind::TooOld, "what's that?");
    let refused = asks(&bench, Err(older)).await.unwrap_err();
    assert_eq!(
        (refused.kind, refused.to_string()),
        (RpcErrorKind::TooOld, GATEWAY_IS_OLDER.to_owned())
    );
    assert_eq!(bench.notes(), []);
}

#[tokio::test]
async fn the_gateway_hears_at_once_that_an_outcome_is_saved() {
    let bench = Bench::new().await;
    bench.follows();
    let (session, mut reports) = bench.local_device.open(None).await;
    for (order, thread) in [
        (1, bench.thread),
        (2, bench.thread),
        (3, ThreadId::made_at(9)),
    ] {
        let over = thread_rpc::PermissionOver {
            permission: id(),
            call: "call-1".into(),
            outcome: outcome(true),
        };
        let what = gateway_rpc::Thread {
            thread,
            command: over.into(),
            parcel: None,
        };
        let its = GatewayEnvelope {
            id: order,
            device: None,
            traceparent: None,
            what: what.into(),
        };
        session.handle_request(its).await;
        let result = loop {
            match meh_testing::soon(reports.recv()).await.unwrap() {
                Report::Answer { order: of, result } if of == order => break result,
                _ => {}
            }
        };
        let refused = result.err().map(|why| why.kind);
        assert_eq!(refused, (order == 3).then_some(RpcErrorKind::NoThread));
    }
    bench.is_not_told().await;
    bench.local_device.set_state(State::default());
    bench.local_device.0.permission_outcomes.notify_one();
    assert_eq!(bench.is_told().await, "THEY SAID YES");
}

#[tokio::test]
async fn an_agent_hears_once_whats_new_was_checked_also_after_a_restart() {
    let mut bench = Bench::new().await;
    bench.hears(true).await;
    bench.local_device = test_worker::restart_local_device(&bench.local_device);
    bench.follows();
    bench.is_not_told().await;
    assert_eq!(bench.notes(), []);
    bench
        .local_device
        .set_state(state_with_an_unchecked_extension());
    bench.local_device.0.permission_outcomes.notify_one();
    bench.is_not_told().await;
    bench.local_device.has_checked_its_extensions(None, false);
    assert_eq!(bench.is_told().await, "THEY SAID YES");
    assert_eq!(bench.notes(), [Some(PermissionEnd::Done)]);
    drop(bench.folder);
}

#[tokio::test]
async fn an_agent_hears_why_whats_new_doesnt_work_here() {
    let bench = Bench::new().await;
    bench
        .local_device
        .set_state(state_with_an_unchecked_extension());
    bench.follows();
    bench.hears(true).await;
    let why = Some("it needs node");
    bench.local_device.has_checked_its_extensions(why, false);
    let told = bench.is_told().await;
    assert!(
        told.contains("doesn't work on this device yet:\ntoy: it needs node"),
        "{told}"
    );
}

#[tokio::test]
async fn whats_tried_again_is_waited_for_but_not_forever() {
    let bench = Bench::new().await;
    bench
        .local_device
        .set_state(state_with_an_unchecked_extension());
    bench.follows();
    bench.hears(true).await;
    let why = Some("there's no internet");
    bench.local_device.has_checked_its_extensions(why, true);
    bench.is_not_told().await;
    passes(GETS_READY_WITHIN + LOOKS_AGAIN_AFTER).await;
    let told = bench.is_told().await;
    assert!(told.contains("toy: there's no internet"), "{told}");
}

#[tokio::test]
async fn an_agent_hears_that_whats_new_couldnt_be_saved() {
    let bench = Bench::new().await;
    bench
        .local_device
        .set_state(state_with_an_unchecked_extension());
    bench.follows();
    bench.hears(true).await;
    bench.local_device.has_checked_but_cant_save_it();
    let told = bench.is_told().await;
    assert!(told.contains("\ntoy: "), "{told}");
}
