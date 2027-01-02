use super::super::{check, delete_gateway_data, move_out, transfer};
use crate::{gateway_server, store, test_worker};
use axum::{body::Body, extract::Request};
use meh_daemon_common::{
    config::{Config, Role},
    home::Home,
    migrate::migrate,
    operation_lock::OperationLock,
    update::rollback::{self, Trial},
};
use meh_gateway::{
    Gateway, GatewayError, OpenStore, STEPS,
    test_harness::{
        Bench, Laptop, OldGatewayHouse, Worker, expect_transfer, expects_ticket, hold_work,
        is_moving, is_waiting_for_start, old_gateway_secrets, stops_answering,
    },
};
use meh_link::{
    api::{
        Endpoint as _, ErrorCode, GatewayRequest, Moved, WorkerCommand,
        devices::FollowNews,
        endpoint,
        gateway_migration::{CheckGateway, SendGateway},
        gateway_rpc,
    },
    client::{self, Client, ClientError},
    keys::DeviceKey,
    pairing::{Bytes, DeviceKind, Introduction},
    release::Version,
};
use meh_proto::id::DeviceId;
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    task::{Context, Waker},
    time::Duration,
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

fn could_host(what: &GatewayRequest) -> bool {
    matches!(
        what,
        GatewayRequest::Worker(gateway_rpc::Worker {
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
    assert_eq!(asked.to_string(), "gpu-2 took too long to respond");
    let there = at(&gpu, "127.0.0.1:1".into());
    let database = gateway.copy_database().unwrap();
    let handed = gateway.send_database(gpu.id, there, database);
    let handed = handed.await.unwrap_err();
    assert_eq!(handed.to_string(), "gpu-2 took too long to respond");
}

#[tokio::test]
async fn what_arrives_may_be_of_any_size_and_the_ticket_stays_good_until_its_taken() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway).id;
    let from = DeviceId::made_at(9);
    let ticket = expect_transfer(gateway, app, from);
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
    assert!(expects_ticket(gateway, &ticket));
    let update = meh_testing::soon(OperationLock::wait_for_update()).await;
    let updates = sends(Some(1)).await;
    assert!(updates.contains("atlas is updating"), "{updates}");
    drop(update);
    assert!(expects_ticket(gateway, &ticket), "it can come again");
    let odd = sends(None).await;
    assert!(odd.contains("couldn't keep"), "{odd}");
    assert!(!expects_ticket(gateway, &ticket));
    assert!(!is_moving(gateway));
}

#[tokio::test]
async fn when_it_goes_wrong_the_old_gateway_carries_on() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (app, mut gpu) = (Laptop::joins(gateway).id, Worker::joins(gateway, 2));
    let worker = test_worker::worker();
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
    let order = gpu
        .is_asked(|what| matches!(what, GatewayRequest::TakeOver(_)))
        .await;
    assert!(!worker.hold_turns(), "no turn begins during a transfer");
    let why = "couldn't keep the gateway's data".into();
    gpu.refuses(gateway, order, why);
    let refused = meh_testing::soon(moving).await.unwrap().unwrap_err();
    assert_eq!(refused.to_string(), "couldn't keep the gateway's data");
    assert_eq!(Config::load(&home).unwrap(), config);
    bench.edits(|_| {}).unwrap();
    assert!(worker.hold_turns(), "it lets turns begin again");

    worker.let_turns();
    let moving = tokio::spawn(transfer(gateway.clone(), Some(worker.clone()), app, gpu.id));
    let order = gpu.is_asked(could_host).await;
    gpu.answers(gateway, order, &there);
    let order = gpu
        .is_asked(|what| matches!(what, GatewayRequest::TakeOver(_)))
        .await;
    assert!(!worker.hold_turns(), "no turn begins during a transfer");
    let too_early = gateway.cancel_transfer(app).unwrap_err();
    assert!(matches!(too_early, GatewayError::Moving(_)), "{too_early}");
    gpu.answers(gateway, order, &());
    let waits = async || is_waiting_for_start(gateway);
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
        "the move was canceled, so atlas is still the gateway"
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
    let paired = client::pair(&address, &code, introduction);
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
    let mut told = stops_answering(gateway);
    told.wait_for(|stops| *stops).await.unwrap();
    drop(told);
    assert!(!stops.is_finished());
    let why = "it has no room".into();
    gpu.refuses(gateway, order, why);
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

fn test_home() -> meh_testing::Scoped<Home> {
    meh_testing::TestDir::new().holds(Home)
}

fn on_trial(home: &Home) -> (PathBuf, Trial) {
    let own = home.0.join("mehd");
    fs::write(&own, "the old one").unwrap();
    rollback::begin_trial(home, &own, Version::own(), "its sum").unwrap();
    fs::write(&own, "the new one").unwrap();
    let trial = Trial::resume(home).unwrap();
    (own, trial)
}

fn everything_in(db: &Path) -> Vec<String> {
    let db = Connection::open(db).unwrap();
    let version: i64 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    let mut all = vec![format!("version {version}")];
    let tables = "SELECT name FROM sqlite_schema WHERE type = 'table'
                  AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name";
    let mut tables = db.prepare(tables).unwrap();
    let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
    for table in tables.map(Result::unwrap) {
        let mut rows = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = rows.column_count();
        let mut rows = rows.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let row: Vec<_> = (0..columns).map(|at| row.get_ref(at).unwrap()).collect();
            all.push(format!("{table}: {row:?}"));
        }
    }
    all
}

#[test]
fn what_a_gateway_kept_before_an_update_is_forgotten_with_the_rest() {
    let home = test_home();
    let kept = home.0.join("updates/before-0.0.1");
    fs::create_dir_all(&kept).unwrap();
    let database = kept.join("gateway.db");
    let keeps = |sql: &str| {
        let _ = fs::remove_file(&database);
        Connection::open(&database)
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        for name in ["secrets.json", "threads.db"] {
            fs::write(kept.join(name), "kept").unwrap();
        }
    };
    let left = || {
        assert!(kept.join("threads.db").exists());
        (database.exists(), kept.join("secrets.json").exists())
    };
    let with_secrets = "CREATE TABLE secrets (name TEXT); INSERT INTO secrets VALUES ('it')";
    keeps("CREATE TABLE changes (slot TEXT)");
    delete_gateway_data(&home, true);
    assert_eq!(left(), (true, false), "it has settings and no secrets");
    keeps(with_secrets);
    delete_gateway_data(&home, true);
    assert_eq!(left(), (false, false));
    for keeps_one in ["CREATE TABLE changes (slot TEXT)", with_secrets] {
        keeps(keeps_one);
        delete_gateway_data(&home, false);
        assert_eq!(left(), (false, false));
    }
}

#[test]
fn going_back_from_the_new_shape_brings_back_each_database_by_itself() {
    let old = r#"{"extensions": {"tools.meh": {"api": 3, "settings": true}}}"#;
    let new = r#"{"extensions": {"tools.meh": {"api": 11, "settings": {}}}}"#;
    let manifests = |shape: &str| {
        let shape = shape.replace('\'', "''");
        let gateway = format!(
            "INSERT OR REPLACE INTO settings VALUES ('extension', 'own:acme', '{shape}');
             DELETE FROM packages;
             INSERT INTO packages VALUES ('mark of {}', '{shape}');
             INSERT OR REPLACE INTO secrets (name, value, since_ms)
                 VALUES ('account/own:acme', '{shape}', 1);",
            shape.len()
        );
        let threads = format!("INSERT OR REPLACE INTO settings VALUES ('tried', '{shape}');");
        [("gateway.db", gateway), ("threads.db", threads)]
    };
    let opens = |name: &str, path: &Path| match name {
        "gateway.db" => drop(OpenStore::open(path).unwrap()),
        _ => drop(store::Store::open(path).unwrap()),
    };
    for ((name, before), (_, after)) in manifests(old).into_iter().zip(manifests(new)) {
        let home = test_home();
        let path = home.0.join(name);
        let steps = match name {
            "gateway.db" => &STEPS[..],
            _ => &store::STEPS[..],
        };
        let mut db = Connection::open(&path).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        migrate(&mut db, None, &steps[..steps.len() - 1]).unwrap();
        db.execute_batch(&before).unwrap();
        drop(db);
        let was = everything_in(&path);

        let (own, trial) = on_trial(&home);
        opens(name, &path);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(&after).unwrap();
        drop(db);
        assert_ne!(everything_in(&path), was, "{name}");
        trial.give_up(&home, &own, "can't start").unwrap();
        assert_eq!(everything_in(&path), was, "{name}");
    }
}

#[test]
fn going_back_works_after_a_move_settled_on_trial() {
    let house = OldGatewayHouse::old();
    let own = DeviceId::made_at(1);
    let from = DeviceId::made_at(9);
    let config = serde_json::json!({
        "device": own,
        "name": "atlas",
        "taken": { "from": from, "name_before": "atlas", "started": true },
    });
    fs::write(house.file("meh.json"), config.to_string()).unwrap();
    let key = DeviceKey::generate();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _in = runtime.enter();
    let gateway = Gateway::open(&house.home.0, own, key, "atlas").unwrap();
    let pending = Config::load(&house.home).unwrap();
    assert!(pending.taken.is_some());
    assert!(rollback::is_on_trial(&house.home));
    let kept = house.file(&format!("updates/before-{}/gateway.db", Version::own()));
    assert!(kept.exists());
    move_out::settle(&gateway, from, true).unwrap();
    let settled = Config::load(&house.home).unwrap();
    assert_eq!(settled.taken, None);
    drop(gateway);
    assert!(kept.exists());
    house.goes_back().unwrap();
    house.the_old_one_reads_it(&old_gateway_secrets(), "after a move settled");
    assert!(!kept.exists());
}

#[tokio::test]
async fn a_gateway_whose_sender_gave_up_while_this_one_waited_isnt_taken() {
    let bench = Bench::new();
    let release = hold_work(&bench.gateway).await;
    let (app, from) = (bench.gateway.id(), DeviceId::made_at(2));
    let ticket = expect_transfer(&bench.gateway, app, from);
    let name = "atlas".to_owned();
    let sent = endpoint::write(&SendGateway {
        from,
        name,
        size: None,
    })
    .unwrap();
    let request = Request::put(sent.path)
        .header("authorization", format!("Bearer {}", ticket.0))
        .body(Body::from("a database"))
        .unwrap();
    let mut router = gateway_server::router(bench.gateway.clone(), None);
    let mut asking = Box::pin(router.call(request));
    let mut nothing_wakes = Context::from_waker(Waker::noop());
    let answer = asking.as_mut().poll(&mut nothing_wakes);
    assert!(answer.is_pending(), "it waits for the renewal");
    drop(asking);
    let _ = release.send(());
    drop(bench.gateway.pause_work().await.unwrap());
    assert!(expects_ticket(&bench.gateway, &ticket));
    assert!(!is_moving(&bench.gateway));
}
