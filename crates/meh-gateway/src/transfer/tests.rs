use super::*;
use crate::test_harness::{Bench, Worker};
use meh_link::{api::GatewayRequest, keys::DeviceKey};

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
