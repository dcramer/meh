use super::super::requests::{finish_pairing, start_pairing};
use crate::gateway::{
    Gateway, GatewayError, Result,
    bench::{Bench, Laptop, Worker, allow, allow_writes, at_once},
};
use meh_link::{
    api::{
        News, WorkerInfo,
        members::{FinishPairing, StartPairing},
    },
    concern::Concern,
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction, Joining, PairError},
    shared::State,
};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub fn code() -> Code {
    "K7Q4M2".parse().unwrap()
}

pub fn device(name: &str) -> Introduction {
    Introduction {
        id: DeviceId::made_at(2),
        key: DeviceKey::generate().public(),
        name: name.into(),
        kind: DeviceKind::Computer,
    }
}

pub fn half_paired(
    gateway: &Gateway,
    device: &Introduction,
    machine: Option<&str>,
) -> Result<FinishPairing> {
    let (joining, message) = Joining::start(&code());
    let asked = StartPairing {
        message,
        own_code: false,
    };
    let started = at_once(start_pairing(gateway.clone(), asked))?;
    let seen = gateway.certificate().fingerprint();
    let (_, confirmation) = joining.prove(&started.message, seen, device)?;
    Ok(FinishPairing {
        pairing: started.pairing,
        introduction: device.clone(),
        confirmation,
        machine: machine.map(str::to_owned),
    })
}

fn pairs(gateway: &Gateway, device: &Introduction) -> Result<()> {
    let asked = half_paired(gateway, device, None)?;
    at_once(finish_pairing(gateway.clone(), asked)).map(drop)
}

pub fn is_over(answer: Result<()>) -> bool {
    matches!(answer, Err(GatewayError::Pairing(PairError::Expired)))
}

#[test]
fn a_device_that_couldnt_be_saved_can_use_its_code_again() {
    let bench = Bench::new();
    let (gateway, before) = (&bench.gateway, bench.shown());
    gateway.offer(code());
    let device = device("atlas");
    let database = bench.refuse("INSERT ON settings WHEN NEW.json LIKE '%atlas 2%'");
    let error = pairs(gateway, &device).unwrap_err();
    assert!(error.to_string().contains("disk full"), "{error}");
    allow(&database);
    assert_eq!(bench.shown(), before);
    assert_eq!(bench.after_a_restart(), before);

    pairs(gateway, &device).unwrap();
    let state = gateway.index().state;
    assert_eq!(state.devices[&device.id].name, "atlas 2");
    assert_eq!(bench.after_a_restart(), bench.shown());
    assert!(is_over(pairs(gateway, &device)), "a code is for one");
}

#[test]
fn a_device_is_never_there_without_the_question_about_it() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    Laptop::joins(gateway);
    gateway.offer(code());
    let device = device("gpu-01");
    let is_asked_about = |state: &State| {
        let its = state.devices.get(&device.id);
        its.map(|its| its.concerns.contains_key(&Concern::Joined))
    };
    let (_, mut news) = gateway.news();
    assert_eq!(bench.refused_at_each_write(|| pairs(gateway, &device)), 2);
    assert_eq!(bench.audited(), ["paired the device gpu-01"]);
    let mut asked = 0;
    while let Ok((_, news)) = news.try_recv() {
        if let News::State {
            state, questions, ..
        } = news
        {
            assert_eq!(is_asked_about(&state), Some(true));
            assert_eq!(questions[0].device, device.id);
            asked += 1;
        }
    }
    assert_eq!(asked, 1, "both come at once");
}

#[test]
fn nobody_is_asked_about_a_device_while_the_only_app_may_be_a_copy() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let laptop = Laptop::joins(gateway);
    bench
        .edits(|state| {
            let its = state.devices.get_mut(&laptop.id).unwrap();
            its.concerns.insert(Concern::CopiedKey, 2);
        })
        .unwrap();
    gateway.offer(code());
    let device = device("gpu-01");
    pairs(gateway, &device).unwrap();
    assert_eq!(
        gateway.index().state.devices[&device.id].concerns,
        BTreeMap::new()
    );
}

#[test]
fn who_finishes_first_has_the_code_and_finishing_again_does_nothing() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    gateway.offer(code());
    let (first, second) = (device("gpu-01"), device("gpu-02"));
    let slower = half_paired(gateway, &second, None).unwrap();
    let finishes = half_paired(gateway, &first, None).unwrap();
    at_once(finish_pairing(gateway.clone(), finishes.clone())).unwrap();
    let before = bench.everything();
    for late in [slower, finishes] {
        let answer = at_once(finish_pairing(gateway.clone(), late));
        assert!(is_over(answer.map(drop)));
        assert_eq!(bench.everything(), before);
    }
}

#[test]
fn a_try_with_the_wrong_proof_lets_nobody_in_and_is_over() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    gateway.offer(code());
    let before = bench.everything();
    let right = half_paired(gateway, &device("gpu-01"), None).unwrap();
    let another = FinishPairing {
        introduction: device("thief"),
        ..right.clone()
    };
    let answer = at_once(finish_pairing(gateway.clone(), another));
    assert!(matches!(
        answer,
        Err(GatewayError::Pairing(PairError::Mismatch))
    ));
    let answer = at_once(finish_pairing(gateway.clone(), right));
    assert!(is_over(answer.map(drop)));
    assert_eq!(bench.everything(), before);
}

#[test]
fn meh_that_is_there_already_isnt_let_in_twice() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let there = Worker::joins(gateway, 3);
    there.reports(gateway, super::home::has("tower", &[]));
    gateway.offer(code());
    let asked = half_paired(gateway, &device("twin"), Some("tower")).unwrap();
    let before = bench.everything();
    let answer = at_once(finish_pairing(gateway.clone(), asked));
    assert!(matches!(answer, Err(GatewayError::SetUpAlready(_))));
    assert_eq!(bench.everything(), before);
}

#[test]
fn a_new_device_is_the_one_you_had_only_while_that_is_gone() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let was = |device: DeviceId| gateway.index().workers[&device].was;
    let (mut old, new) = (Worker::joins(gateway, 3), Worker::joins(gateway, 4));
    old.reports(gateway, super::home::has("tower", &[]));
    new.reports(gateway, super::home::has("tower", &[]));
    assert_eq!(was(new.id), None, "both are there");
    gateway.unlink(old.id, old.link);
    assert_eq!((was(new.id), was(old.id)), (Some(old.id), None));

    old.comes_back(gateway);
    old.reports(gateway, super::home::has("tower", &[]));
    assert_eq!(was(new.id), None);
    let database = bench.refuse_write(1);
    gateway.unlink(old.id, old.link);
    allow_writes(&database);
    assert_eq!(was(new.id), Some(old.id), "also with a full disk");

    let says = WorkerInfo {
        machine: Some("elsewhere".into()),
        was: Some(gateway.id()),
        ..WorkerInfo::default()
    };
    new.reports(gateway, meh_link::api::Report::Info { info: says });
    assert_eq!(was(new.id), None, "only the gateway says so");

    new.reports(gateway, super::home::has("tower", &[]));
    assert_eq!(was(new.id), Some(old.id));
    bench.edits(|state| state.remove_device(old.id)).unwrap();
    assert_eq!(was(new.id), None);
    assert!(bench.opened_again().index().workers[&new.id].was.is_none());
}

#[test]
fn a_kind_of_device_the_gateway_doesnt_know_isnt_let_in() {
    let bench = Bench::new();
    let before = bench.shown();
    bench.gateway.offer(code());
    let device = Introduction {
        kind: DeviceKind::Unknown,
        ..device("fridge")
    };
    let error = pairs(&bench.gateway, &device).unwrap_err().to_string();
    assert!(error.contains("doesn't know this kind"), "{error}");
    assert_eq!(bench.shown(), before);
}
