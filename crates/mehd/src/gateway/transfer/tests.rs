use super::*;
use crate::{
    config::{Config, Role},
    gateway::bench::{Bench, Laptop, Worker},
    gateway_server,
    gateway_transfer::{check, transfer},
    no_agents,
    operation_lock::OperationLock,
};
use axum::{body::Body, extract::Request};
use meh_link::{
    api::{
        Endpoint as _, ErrorCode, Report, What, WorkerCommand,
        devices::FollowNews,
        endpoint,
        moving::{CheckGateway, SendGateway},
        order,
    },
    client::{self, Client, ClientError},
    keys::DeviceKey,
};
use tokio::net::TcpListener;
use tower_service::Service as _;

fn at(gpu: &Worker, address: String) -> Moved {
    Moved {
        gateway: gpu.id,
        key: DeviceKey::generate().public(),
        name: "gpu-2".into(),
        addresses: vec![address],
        certificate: Bytes(vec![0; 32]),
    }
}

fn could_host(what: &What) -> bool {
    matches!(
        what,
        What::Worker(order::Worker {
            command: WorkerCommand::CouldHost(_)
        })
    )
}

#[tokio::test(start_paused = true)]
async fn a_device_that_never_answers_is_slow_and_not_offline() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (app, gpu) = (Laptop::joins(gateway).id, Worker::joins(gateway, 2));

    let asked = check(gateway, app, gpu.id).await.unwrap_err();
    assert_eq!(asked.to_string(), "gpu-2 took too long to answer");
    let there = at(&gpu, "127.0.0.1:1".into());
    let database = gateway.copy_database().unwrap();
    let handed = gateway.send_database(gpu.id, there, database);
    let handed = handed.await.unwrap_err();
    assert_eq!(handed.to_string(), "gpu-2 took too long to answer");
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
    let takes = |what: &What| matches!(what, What::TakeOver(take) if take.size == size);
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
async fn what_arrives_may_be_of_any_size_and_the_ticket_stays_good_until_its_taken() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let from = DeviceId::made_at(9);
    let ticket = gateway.core().access.expect(app, from);
    let sends = async |size: Option<u64>| {
        let name = "atlas".to_owned();
        let sent = endpoint::write(&SendGateway { from, name, size }).unwrap();
        let bytes = vec![0; 2 * SendGateway::MOST];
        let request = Request::put(sent.path)
            .header("authorization", format!("Bearer {}", ticket.0))
            .body(Body::from(bytes))
            .unwrap();
        let answer = gateway_server::router(gateway.clone(), None)
            .call(request)
            .await
            .unwrap();
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
        String::from_utf8(body.unwrap().to_vec()).unwrap()
    };
    let short = sends(Some(1)).await;
    assert!(short.contains("couldn't keep"), "{short}");
    assert!(gateway.core().access.expects(&ticket));
    let update = meh_testing::soon(OperationLock::wait_for_update()).await;
    let updates = sends(Some(1)).await;
    assert!(updates.contains("atlas is updating"), "{updates}");
    drop(update);
    assert!(gateway.core().access.expects(&ticket), "it can come again");
    let odd = sends(None).await;
    assert!(odd.contains("couldn't keep"), "{odd}");
    assert!(!gateway.core().access.expects(&ticket));
    assert!(matches!(gateway.core().access.moving(), Moving::No));
}

#[tokio::test]
async fn when_it_goes_wrong_the_old_gateway_carries_on() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (app, mut gpu) = (Laptop::joins(gateway).id, Worker::joins(gateway, 2));
    let worker = no_agents::worker();
    let home = Home(gateway.folder().to_owned());
    let config = Config {
        role: Role::Gateway {
            listen: vec![],
            port: 1,
            from: None,
            to: None,
        },
        ..Config::load(&home).unwrap()
    };
    config.save(&home).unwrap();

    let listens = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let there = at(&gpu, listens.local_addr().unwrap().to_string());
    let moving = tokio::spawn(transfer(gateway.clone(), Some(worker.clone()), app, gpu.id));
    let order = gpu.is_asked(could_host).await;
    gpu.answers(gateway, order, &there);
    let order = gpu.is_asked(|what| matches!(what, What::TakeOver(_))).await;
    assert!(!worker.hold_turns(), "no turn begins during a transfer");
    let result = Err("couldn't keep the gateway's data".into());
    gpu.reports(gateway, Report::Answer { order, result });
    let refused = meh_testing::soon(moving).await.unwrap().unwrap_err();
    assert_eq!(refused.to_string(), "couldn't keep the gateway's data");
    assert_eq!(Config::load(&home).unwrap(), config);
    bench.edits(|_| {}).unwrap();
    assert!(worker.hold_turns(), "it lets turns begin again");

    worker.let_turns();
    let moving = tokio::spawn(transfer(gateway.clone(), Some(worker.clone()), app, gpu.id));
    let order = gpu.is_asked(could_host).await;
    gpu.answers(gateway, order, &there);
    let order = gpu.is_asked(|what| matches!(what, What::TakeOver(_))).await;
    assert!(!worker.hold_turns(), "no turn begins during a transfer");
    let too_early = gateway.cancel_transfer(app).unwrap_err();
    assert!(matches!(too_early, GatewayError::Moving(_)), "{too_early}");
    gpu.answers(gateway, order, &());
    let waits = async || gateway.core().waits_for_start.is_some();
    meh_testing::until(waits, |waits| *waits).await;
    let goes_there = |config: Config| matches!(config.role, Role::Gateway { to: Some(_), .. });
    assert!(goes_there(Config::load(&home).unwrap()));
    tokio::select! {
        biased;
        _ = OperationLock::wait_for_update() => panic!("an update could begin now"),
        () = std::future::ready(()) => {}
    }
    gateway.report_slow_start(gpu.id, "gpu-2");
    let slow = gateway.index().slow_move.unwrap();
    assert_eq!((slow.to, slow.name.as_str()), (gpu.id, "gpu-2"));
    gateway.cancel_transfer(app).unwrap();
    assert!(
        !goes_there(Config::load(&home).unwrap()),
        "it's saved first"
    );
    assert_eq!(gateway.index().slow_move, None);
    let cancelled = meh_testing::soon(moving).await.unwrap().unwrap_err();
    assert_eq!(
        cancelled.to_string(),
        "the move was cancelled, so atlas is still the gateway"
    );
    assert_eq!(Config::load(&home).unwrap(), config);
    bench.edits(|_| {}).unwrap();
    assert!(worker.hold_turns(), "it lets turns begin again");
    gateway.cancel_transfer(app).unwrap();
    let update = meh_testing::soon(OperationLock::wait_for_update()).await;
    worker.let_turns();
    let moving = tokio::spawn(transfer(gateway.clone(), Some(worker.clone()), app, gpu.id));
    let order = gpu.is_asked(could_host).await;
    gpu.answers(gateway, order, &there);
    let updates = meh_testing::soon(moving).await.unwrap().unwrap_err();
    assert_eq!(
        updates.to_string(),
        "atlas is updating. Try again in a few minutes"
    );
    drop(update);
    bench.edits(|_| {}).unwrap();
    gateway.cancel_transfer(app).unwrap();
    gateway.report_slow_start(gpu.id, "gpu-2");
    assert_eq!(gateway.index().slow_move, None, "nothing waits");

    let own_file = home.0.join("mehd");
    std::fs::write(&own_file, "").unwrap();
    rollback::begin_trial(&home, &own_file, Version::own(), "its sum").unwrap();
    let on_trial = transfer(gateway.clone(), Some(worker.clone()), app, gpu.id)
        .await
        .unwrap_err();
    assert_eq!(
        on_trial.to_string(),
        "atlas was just updated. Try again in a few minutes"
    );

    let own = transfer(gateway.clone(), Some(worker.clone()), app, gateway.id()).await;
    assert_eq!(own.unwrap_err().to_string(), "atlas is the gateway already");
    gateway.unlink(gpu.id, gpu.link);
    let offline = transfer(gateway.clone(), Some(worker.clone()), app, gpu.id).await;
    assert_eq!(offline.unwrap_err().to_string(), "gpu-2 is offline");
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

#[tokio::test(flavor = "multi_thread")]
async fn it_answers_what_it_was_asked_before_it_stops() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let mut gpu = Worker::joins(gateway, 2);
    let any_port = ["127.0.0.1:0".parse().unwrap()];
    let listening = gateway_server::serve(gateway.clone(), None, &any_port)
        .await
        .unwrap();
    let code = gateway.new_code().code.0.parse().unwrap();
    let key = DeviceKey::generate();
    let introduction = Introduction {
        id: DeviceId::made_at(9),
        key: key.public(),
        name: "laptop".into(),
        kind: DeviceKind::App,
    };
    let address = listening[0].to_string();
    let paired = client::pair(&address, &code, false, introduction);
    let app = Client::new(paired.await.unwrap().0, key).unwrap();
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    news.next().await.unwrap();
    let device = gpu.id;
    let mut asked = tokio::spawn(async move { app.ask(CheckGateway { device }).await });
    let order = tokio::select! {
        order = gpu.is_asked(could_host) => order,
        answer = &mut asked => panic!("{answer:?}"),
    };

    let stopping = gateway.clone();
    let stops = tokio::spawn(async move { stopping.finishes_answers(Duration::MAX).await });
    let mut told = gateway.0.stops_answering.subscribe();
    told.wait_for(|stops| *stops).await.unwrap();
    drop(told);
    assert!(!stops.is_finished());
    let result = Err("it has no room".into());
    gpu.reports(gateway, Report::Answer { order, result });
    let answer = meh_testing::soon(asked).await.unwrap().unwrap_err();
    let is_its_own = matches!(
        &answer,
        ClientError::Refused {
            code: ErrorCode::Refused,
            ..
        }
    );
    assert!(is_its_own, "{answer}");
    meh_testing::soon(stops).await.unwrap();
    drop(news);
}
