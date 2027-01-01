use super::*;
use crate::test_harness::{self, Bench, Laptop, Worker};
use meh_link::{
    api::{
        GatewayRequest, Listed, WorkerInfo, gateway_migration::BlockingThread, updates::UpdateThere,
    },
    keys::DeviceKey,
    release::BuildNumber,
};
use meh_proto::{
    content::Block,
    event::{BackgroundTask, Event, EventKind, TurnEnd, Usage},
    id::{MessageId, ProfileId, ProjectId, ThreadId},
    thread::Summary,
};
use meh_testing::PatchSummary as _;
use std::collections::BTreeMap;

fn at(gpu: &Worker, address: String) -> Moved {
    Moved {
        gateway: gpu.id,
        key: DeviceKey::generate().public(),
        name: "gpu-2".into(),
        addresses: vec![address],
        certificate: Bytes(vec![0; 32]),
    }
}

#[tokio::test]
async fn its_database_goes_once_and_only_to_who_takes_over() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let [mut gpu, other] = [2, 3].map(|at| Worker::joins(gateway, at));
    let there = at(&gpu, "127.0.0.1:1".into());
    let database = gateway.copy_database().unwrap();
    let size = database.size().unwrap();
    let (hands, to) = (gateway.clone(), gpu.id);
    let handing = tokio::spawn(async move { hands.send_database(to, there, database).await });
    let takes =
        |what: &GatewayRequest| matches!(what, GatewayRequest::TakeOver(take) if take.size == size);
    let order = gpu.is_asked(takes).await;
    assert!(gateway.take_database(other.id).await.is_err());
    let body = gateway.take_database(gpu.id).await.unwrap();
    assert!(gateway.take_database(gpu.id).await.is_err());
    let sent = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    assert_eq!(sent.len() as u64, size);
    assert!(sent.starts_with(b"SQLite format 3"));
    gpu.answers(gateway, order, &());
    meh_testing::soon(handing).await.unwrap().unwrap();

    let there = at(&gpu, "127.0.0.1:1".into());
    let database = gateway.copy_database().unwrap();
    let hands = gateway.clone();
    let handing = tokio::spawn(async move { hands.send_database(to, there, database).await });
    gpu.is_asked(takes).await;
    let body = gateway.take_database(gpu.id).await.unwrap();
    gateway.unlink(gpu.id, gpu.link);
    let cut_off = meh_testing::soon(handing).await.unwrap().unwrap_err();
    assert!(matches!(cut_off, GatewayError::CutOff(_)), "{cut_off}");
    let cut_off = axum::body::to_bytes(body, usize::MAX).await;
    assert!(cut_off.is_err(), "who comes too late doesn't get all of it");
}

#[tokio::test]
async fn a_vpn_that_only_leads_out_isnt_called_a_way_in_or_a_local_network() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let entrance = |through, at: &str| Entrance {
        through,
        at: at.parse().unwrap(),
    };
    let all = [
        entrance(Through::Network, "192.168.1.24:7433"),
        entrance(Through::Vpn, "100.101.2.3:7433"),
        entrance(Through::OnlyOut, "10.64.12.7:7433"),
        entrance(Through::Itself, "127.0.0.1:7433"),
    ];
    gateway.save_addresses(&all).unwrap();
    let index = gateway.index();
    let own = index.state.devices[&gateway.id()].gateway.clone().unwrap();
    assert_eq!(
        own.addresses,
        ["100.101.2.3:7433", "192.168.1.24:7433", "10.64.12.7:7433"]
    );
    assert_eq!(own.on_a_vpn, ["100.101.2.3:7433"]);
    assert_eq!(own.only_lead_out, ["10.64.12.7:7433"]);
}

#[tokio::test]
async fn only_the_gateway_looks_like_one_once_no_move_is_going_on() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let before = Worker::joins(gateway, 2).id;
    let at_home = Entrance {
        through: Through::Network,
        at: "192.168.1.24:7433".parse().unwrap(),
    };
    let look_like_one = || {
        let devices = gateway.index().state.devices;
        let those = devices.into_iter().filter(|(_, its)| its.gateway.is_some());
        those.map(|(id, _)| id).collect::<Vec<_>>()
    };
    gateway.save_addresses(&[at_home]).unwrap();
    let put_back = gateway.core().save(While::ItMoves, Keep::ForSure, |step| {
        step.edit(|state| {
            let its = state.devices[&gateway.id()].gateway.clone();
            state.devices.get_mut(&before).unwrap().gateway = its;
            Ok(())
        })
    });
    put_back.unwrap();

    gateway.accept_only(before);
    gateway.save_addresses(&[at_home]).unwrap();
    assert_eq!(look_like_one().len(), 2, "the move isn't over");
    gateway.core().moves(Moving::No);
    gateway.save_addresses(&[at_home]).unwrap();
    assert_eq!(look_like_one(), [gateway.id()]);
}

#[test]
fn move_blockers_names_running_threads_on_both_devices() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let target = Worker::joins(gateway, 2);
    assert_eq!(
        gateway.move_blockers(app, target.id).unwrap().threads,
        vec![]
    );
    let running = |title: &str| {
        let mut summary: Summary = meh_testing::thread_summary(title, ProfileId::made_at(1), 0);
        summary.patch("running", true);
        summary
    };
    let idle: Summary = meh_testing::thread_summary("Idle", ProfileId::made_at(1), 0);
    let target_thread = ThreadId::made_at(1);
    let own_thread = ThreadId::made_at(2);
    let idle_thread = ThreadId::made_at(3);
    let project = ProjectId::made_at(1);
    let threads = |each: &[(ThreadId, Summary)]| {
        each.iter()
            .map(|(thread, summary)| (*thread, (project, summary.clone())))
            .collect::<BTreeMap<_, _>>()
    };
    target.reports(
        gateway,
        test_harness::hello(
            WorkerInfo::default(),
            threads(&[(target_thread, running("Target work"))]),
        ),
    );
    let own = gateway.id();
    let (link, _orders) = gateway.link(own);
    gateway
        .report(
            own,
            link,
            vec![test_harness::hello(
                WorkerInfo::default(),
                threads(&[(own_thread, running("Own work")), (idle_thread, idle)]),
            )],
        )
        .unwrap();
    let expected = vec![
        BlockingThread {
            thread: target_thread,
            title: "Target work".into(),
            device: target.id,
            device_name: gateway.index().state.device_name(target.id),
        },
        BlockingThread {
            thread: own_thread,
            title: "Own work".into(),
            device: own,
            device_name: gateway.index().state.device_name(own),
        },
    ];
    assert_eq!(
        gateway.move_blockers(app, target.id).unwrap().threads,
        expected
    );
    let refused = gateway.check_transfer_to(app, target.id).unwrap_err();
    let why = refused.to_string();
    assert!(why.contains("running a thread"), "{why}");
    assert_eq!(refused.blocked_by(), expected);
    let refused = gateway.check_transfer(app).unwrap_err();
    assert_eq!(refused.blocked_by(), &expected[1..]);
}

#[test]
fn move_blockers_include_left_background_and_hide_unlisted_titles() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let target = Worker::joins(gateway, 2);
    let project = ProjectId::made_at(1);
    let left = |title: &str| {
        let mut summary = meh_testing::thread_summary(title, ProfileId::made_at(1), 0);
        summary.background.push(BackgroundTask {
            id: "left".into(),
            subject: "tests".into(),
            since_ms: None,
            is_left: true,
            helper: None,
        });
        summary
    };
    let target_left = ThreadId::made_at(1);
    let target_summary = left("Left behind");
    assert!(!target_summary.now().is_running());
    assert!(target_summary.blocks_move());
    target.reports(
        gateway,
        test_harness::hello(
            WorkerInfo::default(),
            [(target_left, (project, target_summary))]
                .into_iter()
                .collect::<BTreeMap<_, _>>(),
        ),
    );
    let hidden = ThreadId::made_at(2);
    let hidden_summary = left("Hidden automation");
    let hidden_listed = Listed::new(gateway.id(), project, hidden_summary);
    gateway
        .core()
        .index
        .index_mut()
        .threads
        .insert(hidden, hidden_listed);
    let expected = vec![
        BlockingThread {
            thread: target_left,
            title: "Left behind".into(),
            device: target.id,
            device_name: gateway.index().state.device_name(target.id),
        },
        BlockingThread {
            thread: hidden,
            title: String::new(),
            device: gateway.id(),
            device_name: gateway.index().state.device_name(gateway.id()),
        },
    ];
    assert_eq!(
        gateway.move_blockers(app, target.id).unwrap().threads,
        expected
    );
    let refused = gateway.check_transfer_to(app, target.id).unwrap_err();
    assert_eq!(refused.blocked_by(), expected);
    let refused = gateway.check_transfer(app).unwrap_err();
    assert_eq!(refused.blocked_by(), &expected[1..]);
    let failure = RpcError::new(RpcErrorKind::Other, "no").with_blocked_by(vec![
        expected[0].clone(),
        BlockingThread {
            title: "Leaked title".into(),
            ..expected[1].clone()
        },
    ]);
    let hidden_by_gateway = gateway.hide_unlisted_blocker_titles(GatewayError::Worker(failure));
    assert_eq!(hidden_by_gateway.blocked_by(), expected);
}

fn carries_on_at_once() -> Summary {
    let mut summary = meh_testing::thread_summary("Carries on", ProfileId::made_at(1), 0);
    let say = Event {
        seq: 2,
        at_ms: 0,
        kind: EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("again")],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        },
    };
    let end = Event {
        seq: 3,
        at_ms: 0,
        kind: EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default().into(),
            nothing_for_you: false,
            goes_on: true,
        },
    };
    summary.apply(&say).unwrap();
    summary.apply(&end).unwrap();
    summary
}

#[test]
fn move_blockers_checks_the_same_move_rules_and_carries_on_turns() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let target = Worker::joins(gateway, 2);
    let same = |to| {
        let by_blockers = gateway.move_blockers(app, to).unwrap_err().to_string();
        let by_check = gateway.check_transfer_to(app, to).unwrap_err().to_string();
        assert_eq!(by_blockers, by_check);
    };
    same(gateway.id());

    let project = ProjectId::made_at(1);
    let thread = ThreadId::made_at(1);
    let listed = Listed::new(gateway.id(), project, carries_on_at_once());
    assert!(listed.status.is_running, "status counts it as running");
    assert!(listed.summary.blocks_move(), "and it still blocks a move");
    target.reports(
        gateway,
        test_harness::hello(
            WorkerInfo {
                online: true,
                update: UpdateThere {
                    release: Version::own().to_string(),
                    number: Some(BuildNumber::own()),
                    ..UpdateThere::default()
                },
                ..WorkerInfo::default()
            },
            [(thread, (project, listed.summary))]
                .into_iter()
                .collect::<BTreeMap<_, _>>(),
        ),
    );
    let expected = vec![BlockingThread {
        thread,
        title: "Carries on".into(),
        device: target.id,
        device_name: gateway.index().state.device_name(target.id),
    }];
    assert_eq!(
        gateway.move_blockers(app, target.id).unwrap().threads,
        expected
    );
    assert_eq!(
        gateway
            .check_transfer_to(app, target.id)
            .unwrap_err()
            .blocked_by(),
        expected
    );

    let home = Home(gateway.folder().to_owned());
    let own_file = gateway.folder().join("mehd");
    std::fs::write(&own_file, "").unwrap();
    rollback::begin_trial(&home, &own_file, Version::own(), "its sum").unwrap();
    same(target.id);

    target.reports(
        gateway,
        test_harness::hello(
            WorkerInfo {
                online: true,
                update: UpdateThere {
                    release: "0.0.1".into(),
                    number: Some(BuildNumber::new(1)),
                    ..UpdateThere::default()
                },
                ..WorkerInfo::default()
            },
            BTreeMap::new(),
        ),
    );
    same(target.id);

    gateway.unlink(target.id, target.link);
    same(target.id);
}
