use super::*;
use crate::{
    config::{Config, Role},
    gateway::bench::{Bench, Laptop, Worker},
    moving::{could_move, hand_over},
    no_agents,
};
use meh_link::{
    api::{Report, What, WorkerCommand},
    keys::DeviceKey,
};
use tokio::net::TcpListener;

fn at(gpu: &Worker, address: String) -> Moved {
    Moved {
        gateway: gpu.id,
        key: DeviceKey::generate().public(),
        name: "gpu-2".into(),
        addresses: vec![address],
        certificate: Bytes(vec![0; 32]),
    }
}

#[tokio::test(start_paused = true)]
async fn a_device_that_never_answers_is_slow_and_not_offline() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (app, gpu) = (Laptop::joins(gateway).id, Worker::joins(gateway, 2));

    let asked = could_move(gateway, app, gpu.id).await.unwrap_err();
    assert_eq!(asked.to_string(), "gpu-2 took too long to answer");
    let there = at(&gpu, "127.0.0.1:1".into());
    let handed = gateway.hand(gpu.id, there, Bytes(vec![]), Duration::from_secs(10));
    let handed = handed.await.unwrap_err();
    assert_eq!(handed.to_string(), "gpu-2 took too long to answer");
}

#[tokio::test]
async fn when_it_goes_wrong_the_old_gateway_carries_on() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (app, mut gpu) = (Laptop::joins(gateway).id, Worker::joins(gateway, 2));
    let worker = no_agents::worker();
    gateway.has_worker(worker.clone());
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
    let moving = tokio::spawn(hand_over(gateway.clone(), app, gpu.id));
    let could_host = |what: &What| {
        matches!(
            what,
            What::Worker(order::Worker {
                command: WorkerCommand::CouldHost(_)
            })
        )
    };
    let order = gpu.is_asked(could_host).await;
    gpu.answers(gateway, order, &there);
    let order = gpu.is_asked(|what| matches!(what, What::TakeOver(_))).await;
    let result = Err("couldn't keep the gateway's data".into());
    gpu.reports(gateway, Report::Answer { order, result });
    let refused = meh_testing::soon(moving).await.unwrap().unwrap_err();
    assert_eq!(refused.to_string(), "couldn't keep the gateway's data");
    assert_eq!(Config::load(&home).unwrap(), config);
    bench.edits(|_| {}).unwrap();
    assert!(worker.hold_turns(), "it lets turns begin again");

    let own = hand_over(gateway.clone(), app, gateway.id()).await;
    assert_eq!(own.unwrap_err().to_string(), "atlas is the gateway already");
    gateway.unlink(gpu.id, gpu.link);
    let offline = hand_over(gateway.clone(), app, gpu.id).await;
    assert_eq!(offline.unwrap_err().to_string(), "gpu-2 is offline");
}
