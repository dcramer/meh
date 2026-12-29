mod codes;
mod copies;
mod home;
mod join_requests;
mod pairing;
mod questions;
mod removing;
mod replacing;
mod signing_in;
mod switches;

use super::requests::{leave, remove_device, resume_device, settle_question, suspend_device};
use crate::{
    Gateway, GatewayError, Result,
    shared::access::Caller,
    test_harness::{Bench, Laptop, Worker},
};
use meh_link::{
    api::{
        Scope,
        members::{Leave, RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
    },
    trust_alert::TrustAlert,
};
use meh_proto::id::DeviceId;

struct Members {
    bench: Bench,
    laptop: DeviceId,
    worker: Worker,
}

impl Members {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway).id;
        let worker = Worker::joins(&bench.gateway, 2);
        Self {
            bench,
            laptop,
            worker,
        }
    }

    fn gateway(&self) -> Gateway {
        self.bench.gateway.clone()
    }

    fn caller(&self, device: DeviceId) -> Caller {
        self.gateway().lets_in(device, &[Scope::Member]).unwrap()
    }

    fn is_asked_about(&self, device: DeviceId, question: TrustAlert) {
        let asks = self.bench.edits(|state| {
            let its = state.devices.get_mut(&device).unwrap();
            its.concerns.insert(question, 1);
        });
        asks.unwrap();
    }

    fn is_there(&self, device: DeviceId) -> bool {
        self.gateway().index().state.devices.contains_key(&device)
    }
}

fn why(refused: Result<()>) -> String {
    match refused {
        Err(GatewayError::Worker(why)) => why.to_string(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_device_is_suspended_until_its_resumed_and_each_is_in_the_log_once() {
    let its = Members::new();
    let (gateway, device) = (its.gateway(), its.worker.id);
    let by = || its.caller(its.laptop);
    its.is_asked_about(device, TrustAlert::CopiedKey);
    for _ in 0..2 {
        let asked = SuspendDevice { device };
        suspend_device(gateway.clone(), by(), asked).await.unwrap();
    }
    let suspended = gateway.index().state.devices[&device].suspended.unwrap();
    assert_eq!(suspended.why, Some(TrustAlert::CopiedKey));
    assert!(!gateway.is_linked(device), "it's out at once");
    for _ in 0..2 {
        let asked = ResumeDevice {
            device,
            since_ms: None,
        };
        resume_device(gateway.clone(), by(), asked).await.unwrap();
    }
    assert_eq!(its.bench.audited(), ["blocked gpu-2", "unblocked gpu-2"]);
}

#[tokio::test]
async fn nobody_answers_a_question_about_itself_or_while_theres_one() {
    let its = Members::new();
    let (gateway, device) = (its.gateway(), its.worker.id);
    let by = || its.caller(its.laptop);
    its.is_asked_about(its.laptop, TrustAlert::Joined);
    its.is_asked_about(device, TrustAlert::Joined);
    let settles = |device, question| {
        let asked = SettleQuestion {
            device,
            question,
            since_ms: None,
        };
        settle_question(gateway.clone(), by(), asked)
    };
    for device in [its.laptop, device] {
        let refused = why(settles(device, TrustAlert::Joined).await);
        assert!(refused.contains("this device itself"), "{refused}");
    }
    let asked = SuspendDevice { device };
    let refused = why(suspend_device(gateway.clone(), by(), asked).await);
    assert!(refused.contains("this device itself"), "{refused}");
    let asked = RemoveDevice { device };
    let refused = why(remove_device(gateway.clone(), by(), asked).await);
    assert!(refused.contains("this device itself"), "{refused}");

    let trusted = its.bench.edits(|state| {
        let laptop = state.devices.get_mut(&its.laptop).unwrap();
        laptop.concerns.clear();
    });
    trusted.unwrap();
    settles(device, TrustAlert::Joined).await.unwrap();
    settles(device, TrustAlert::Joined).await.unwrap();
    assert_eq!(its.bench.audited(), ["said gpu-2 is theirs"]);
    its.is_asked_about(device, TrustAlert::Outdated);
    let outdated = settles(device, TrustAlert::Outdated).await.unwrap_err();
    assert!(outdated.to_string().contains("once the device is updated"));
}

#[tokio::test]
async fn a_device_can_always_leave_but_the_gateway_stays() {
    let its = Members::new();
    let (gateway, device) = (its.gateway(), its.worker.id);
    let own = gateway.id();
    let stays = [
        why(leave(gateway.clone(), its.caller(own), Leave {}).await),
        why(remove_device(
            gateway.clone(),
            its.caller(its.laptop),
            RemoveDevice { device: own },
        )
        .await),
        why(suspend_device(
            gateway.clone(),
            its.caller(its.laptop),
            SuspendDevice { device: own },
        )
        .await),
    ];
    assert!(stays.iter().all(|why| why.contains("your gateway")));
    for _ in 0..2 {
        let asked = RemoveDevice { device };
        let by = its.caller(its.laptop);
        remove_device(gateway.clone(), by, asked).await.unwrap();
    }
    assert!(!its.is_there(device));
    its.is_asked_about(its.laptop, TrustAlert::Joined);
    let itself = its.caller(its.laptop);
    leave(gateway.clone(), itself, Leave {}).await.unwrap();
    assert!(!its.is_there(its.laptop));
    assert_eq!(its.bench.audited(), ["removed gpu-2", "removed laptop"]);
}

#[tokio::test]
async fn who_was_let_in_before_it_went_changes_nothing_any_more() {
    let its = Members::new();
    let (gateway, device) = (its.gateway(), its.worker.id);
    let (before, late) = (its.caller(its.laptop), its.caller(its.laptop));
    let goes_out = its.bench.edits(|state| {
        let laptop = state.devices.get_mut(&its.laptop).unwrap();
        laptop.suspended = Some(laptop.suspended_at(1));
    });
    goes_out.unwrap();
    let asked = RemoveDevice { device };
    let refused = remove_device(gateway.clone(), before, asked).await;
    assert!(matches!(refused, Err(GatewayError::Suspended)));
    let removed = its.bench.edits(|state| state.remove_device(its.laptop));
    removed.unwrap();
    let refused = remove_device(gateway.clone(), late, asked).await;
    assert!(matches!(refused, Err(GatewayError::NotPaired)));
    assert!(its.is_there(device));
}
