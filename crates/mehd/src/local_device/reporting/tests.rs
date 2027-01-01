use super::*;
use crate::{local_device::tests::with_a_thread, test_worker};
use meh_link::{
    api::{GatewayEnvelope, ThreadCommand, gateway_rpc, worker_rpc},
    pairing::Bytes,
};
use meh_proto::{
    event::{ContextUsed, Event, Response},
    id::ArtifactId,
};
use serde_json::Value;
use std::collections::BTreeSet;

#[tokio::test]
async fn a_devices_answer_comes_after_what_it_changed() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let thread = with_a_thread(&local_device, &folder).await;
    let (session, mut reports) = local_device.open(None).await;
    for id in 1..=50 {
        let title = format!("Title {id}");
        let command = ThreadCommand::Rename {
            title: title.clone(),
        };
        let what = gateway_rpc::Thread {
            thread,
            command: command.into(),
            parcel: None,
        };
        let order = GatewayEnvelope {
            id,
            device: None,
            traceparent: None,
            what: what.into(),
        };
        session.handle_request(order).await;
        let mut shown = String::new();
        loop {
            match meh_testing::soon(reports.recv()).await.unwrap() {
                Report::Thread { summary, .. } => shown = summary.title,
                Report::Answer { order, result } => {
                    result.unwrap();
                    assert_eq!((order, shown), (id, title));
                    break;
                }
                _ => {}
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_device_that_falls_behind_pauses_before_it_says_all_it_has_again() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let (_session, mut reports) = local_device.open(None).await;
    let mut hellos = vec![];
    while hellos.len() < 3 {
        let report = meh_testing::soon(reports.recv()).await.unwrap();
        if matches!(report, Report::Hello { .. }) {
            hellos.push(tokio::time::Instant::now());
            let load = Report::Load {
                load: Default::default(),
            };
            for _ in 0..3000 {
                let _ = local_device.0.reporting.reports.send(load.clone());
            }
        }
    }
    for two in hellos.windows(2) {
        assert!(two[1] - two[0] >= BETWEEN_HELLOS);
    }
}

async fn rename_while_behind(
    local_device: &LocalDevice,
    folder: &meh_testing::TestDir,
) -> (Session, mpsc::Receiver<Report>, ThreadId) {
    let thread = with_a_thread(local_device, folder).await;
    let (target, was) = local_device.0.worker.all().unwrap()[&thread].clone();
    let (session, mut reports) = local_device.open(None).await;
    let is_hello = |report: &Report| matches!(report, Report::Hello { .. });
    while !is_hello(&reports.recv().await.unwrap()) {}
    for _ in 0..3000 {
        local_device.report(Report::Thread {
            thread,
            target,
            summary: Box::new(was.clone()),
        });
    }
    let renamed = local_device.worker().rename(thread, "New title".into());
    renamed.await.unwrap();
    (session, reports, thread)
}

async fn title_before(
    reports: &mut mpsc::Receiver<Report>,
    thread: ThreadId,
    is_last: impl Fn(&Report) -> bool,
) -> String {
    let mut title = String::new();
    loop {
        match reports.recv().await.unwrap() {
            report if is_last(&report) => return title,
            Report::Hello { threads, .. } => title = threads[&thread].1.title.clone(),
            Report::Thread { summary, .. } => title = summary.title,
            _ => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn what_a_thread_was_in_a_pause_never_comes_after_what_it_is() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let (session, mut reports, thread) = rename_while_behind(&local_device, &folder).await;
    session.answer(1, Ok(Value::Null)).await;
    let is_answer = |report: &Report| matches!(report, Report::Answer { .. });
    let title = title_before(&mut reports, thread, is_answer).await;
    assert_eq!(title, "New title");
}

#[tokio::test(start_paused = true)]
async fn a_devices_question_comes_after_what_it_changed() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let (_session, mut reports, thread) = rename_while_behind(&local_device, &folder).await;
    let what = worker_rpc::Threads {
        target: local_device.worker().target(thread).unwrap(),
        only: None,
        in_its_group: false,
        with_families: false,
    };
    assert!(local_device.line().unwrap().asks(1, what.into()).await);
    let is_question = |report: &Report| {
        matches!(
            report,
            Report::Ask {
                what: WorkerRequest::Threads(_),
                ..
            }
        )
    };
    let title = title_before(&mut reports, thread, is_question).await;
    assert_eq!(title, "New title");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_can_be_read_of_a_thread_was_already_reported() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let thread = with_a_thread(&local_device, &folder).await;
    let worker = local_device.worker().clone();
    let mut updates = worker.updates();
    let (renames, is_read) = (10, std::sync::mpsc::channel());
    let mut title = worker.summary(thread).unwrap().title;
    let reader = std::thread::spawn(move || {
        let is_last = format!("Title {renames}");
        while title != is_last {
            let now = worker.summary(thread).unwrap().title;
            if now == title {
                continue;
            }
            let mut reported = vec![];
            while let Ok(update) = updates.try_recv() {
                if let Update::Event { summary, .. } = update {
                    reported.push(summary.title);
                }
            }
            assert!(reported.contains(&now), "{now} isn't in {reported:?}");
            title = now;
            is_read.0.send(()).unwrap();
        }
    });
    for id in 1..=renames {
        let renamed = local_device.worker().rename(thread, format!("Title {id}"));
        renamed.await.unwrap();
        if is_read.1.recv().is_err() {
            break;
        }
    }
    reader.join().unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_device_that_cant_say_all_it_has_ends_its_session() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let (_session, mut reports, _) = rename_while_behind(&local_device, &folder).await;
    let artifacts = local_device.home().worker_artifacts_db();
    let artifacts = rusqlite::Connection::open(artifacts).unwrap();
    artifacts.execute("DROP TABLE artifacts", []).unwrap();
    while meh_testing::soon(reports.recv()).await.is_some() {}
    assert!(!local_device.reaches_gateway());
}

#[tokio::test(start_paused = true)]
async fn a_terminal_that_never_stops_holds_up_no_answers() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let (session, mut reports) = local_device.open(None).await;
    let says = |many: usize| {
        for at in 0..many {
            let bytes = meh_link::pairing::Bytes(vec![b'a']);
            let chunk = meh_link::api::TerminalChunk {
                at: at as u64,
                bytes,
            };
            let terminal = "one".to_owned();
            let _ = local_device
                .0
                .reporting
                .reports
                .send(Report::Terminal { terminal, chunk });
        }
    };
    let is_hello = |report: &Report| matches!(report, Report::Hello { .. });
    while !is_hello(&reports.recv().await.unwrap()) {}
    says(3000);
    for order in 0..10 {
        session.answer(order, Ok(Value::Null)).await;
    }
    let (mut hellos, mut answers, mut chunks) = (0, 0, 0);
    let mut each = tokio::time::interval(Duration::from_millis(100));
    let mut ticks = 0;
    while ticks < 100 {
        tokio::select! {
            _ = each.tick() => {
                ticks += 1;
                says(100);
            }
            Some(report) = reports.recv() => {
                hellos += usize::from(is_hello(&report));
                answers += usize::from(matches!(report, Report::Answer { .. }));
                chunks += usize::from(matches!(report, Report::Terminal { .. }));
            }
        }
    }
    assert_eq!((hellos, answers), (1, 10));
    assert!(chunks > 9000, "{chunks}");
}

#[tokio::test]
async fn watching_a_thread_replays_its_current_live_status() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let thread = with_a_thread(&local_device, &folder).await;
    let live = meh_proto::event::Live::Thinking {
        summary: Some("Checking tests".into()),
    };
    local_device.worker().set_live_status(thread, &live);
    let (session, mut reports) = local_device.open(None).await;
    let order = GatewayEnvelope {
        id: 1,
        device: None,
        traceparent: None,
        what: gateway_rpc::Watch {
            thread,
            watch: true,
        }
        .into(),
    };
    session.handle_request(order).await;
    loop {
        match meh_testing::soon(reports.recv()).await.unwrap() {
            Report::Live {
                thread: its,
                live: heard,
            } if its == thread => {
                assert_eq!(heard, live);
                break;
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn watching_a_thread_replays_live_status_under_backpressure() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let thread = with_a_thread(&local_device, &folder).await;
    let live = meh_proto::event::Live::Thinking {
        summary: Some("Under backpressure".into()),
    };
    local_device.worker().set_live_status(thread, &live);
    let (session, mut reports) = local_device.open(None).await;
    let out = session.out.upgrade().unwrap();
    while out
        .try_send(Report::Load {
            load: Default::default(),
        })
        .is_ok()
    {}
    let order = GatewayEnvelope {
        id: 1,
        device: None,
        traceparent: None,
        what: gateway_rpc::Watch {
            thread,
            watch: true,
        }
        .into(),
    };
    session.handle_request(order).await;
    loop {
        match meh_testing::soon(reports.recv()).await.unwrap() {
            Report::Live {
                thread: its,
                live: heard,
            } if its == thread => {
                assert_eq!(heard, live);
                break;
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_context_figure_reaches_the_gateway_even_with_nothing_after_it() {
    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let thread = with_a_thread(&local_device, &folder).await;
    let (target, summary) = local_device.0.worker.all().unwrap()[&thread].clone();
    let reports = |kind| {
        let update = Update::Event {
            thread,
            target,
            event: Event {
                seq: summary.seq,
                at_ms: 1,
                kind,
            },
            summary: Box::new(summary.clone()),
        };
        local_device.describe(update, &Watched::default())
    };
    let context = reports(EventKind::ContextUsed(ContextUsed::default()));
    assert!(matches!(&context[..], [Report::Thread { .. }]));
    assert!(reports(EventKind::Responded(Response::default())).is_empty());
}

#[tokio::test]
async fn a_create_from_a_link_that_dropped_is_done_before_its_artifact_is_deleted() {
    use meh_link::api::{
        artifacts::{ArtifactLocation, CreateArtifactRequest},
        worker_commands::{CreateArtifact, DeleteArtifact, WorkerCommand},
    };
    use meh_proto::artifact::{ArtifactKind, INDEX_HTML};

    let folder = meh_testing::TestDir::new();
    let local_device = test_worker::local_device(&folder);
    let thread = with_a_thread(&local_device, &folder).await;
    let order = |id, command: WorkerCommand| GatewayEnvelope {
        id,
        device: None,
        traceparent: None,
        what: gateway_rpc::Worker { command }.into(),
    };
    let all_it_has = |report| match report {
        Report::Artifacts { artifacts, ids } => ids.map(|ids| (artifacts.len(), ids)),
        _ => None,
    };
    let (old, mut unheard) = local_device.open(None).await;
    let (new, mut reports) = local_device.open(None).await;
    let first = loop {
        if let Some(first) = all_it_has(meh_testing::soon(reports.recv()).await.unwrap()) {
            break first;
        }
    };
    assert_eq!(first, (0, BTreeSet::new()));
    let artifact = ArtifactId::made_at(1);
    let request = CreateArtifactRequest {
        thread,
        kind: ArtifactKind::Widget,
        name: "Board".into(),
        icon: None,
        files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>Hi</h1>".to_vec()))]),
        initial_state: None,
        idempotency_key: None,
    };
    let create = CreateArtifact {
        artifact,
        location: ArtifactLocation {
            owner: thread,
            space: None,
        },
        is_sandboxed: false,
        request: Box::new(request),
    };
    let still_busy = local_device.0.artifact_orders.lock().await;
    old.handle_request(order(1, create.into())).await;
    meh_testing::comes_to_rest().await;
    assert!(local_device.0.artifacts.ids().unwrap().is_empty());
    let delete = DeleteArtifact { artifact };
    new.handle_request(order(2, delete.into())).await;
    meh_testing::comes_to_rest().await;
    drop(still_busy);
    for (reports, id) in [(&mut unheard, 1), (&mut reports, 2)] {
        loop {
            match meh_testing::soon(reports.recv()).await.unwrap() {
                Report::Answer { order, result } if order == id => break drop(result.unwrap()),
                _ => {}
            }
        }
    }
    assert!(local_device.0.artifacts.ids().unwrap().is_empty());
}
