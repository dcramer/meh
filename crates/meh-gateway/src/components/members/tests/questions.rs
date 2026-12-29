use super::{super::questions, Members};
use crate::{bench::at_once, shared::access::may_answer};
use meh_link::{
    api::members::{Answer, RemoveDevice, SettleQuestion, SuspendDevice},
    pairing::DeviceKind,
    trust_alert::{Suspended, TrustAlert},
};

#[test]
fn questions_come_oldest_first_and_a_suspended_device_has_none() {
    let its = Members::new();
    let (laptop, worker) = (its.laptop, its.worker.id);
    let asks = |step: &dyn Fn(&mut meh_link::shared::State)| {
        its.bench.edits(|state| step(state)).unwrap();
        let index = its.gateway().index();
        assert_eq!(index.questions, questions(&index.state));
        assert_eq!(index.may_answer, may_answer(&index.state));
        let again = its.bench.opened_again().index();
        assert_eq!(again.questions, index.questions);
        assert_eq!(again.may_answer, index.may_answer);
        let all = index.questions.iter().map(|it| (it.device, it.about));
        (all.collect::<Vec<_>>(), index.may_answer.contains(&laptop))
    };
    let joined = (worker, TrustAlert::Joined);
    let asked = asks(&|state| {
        let its = state.devices.get_mut(&worker).unwrap();
        its.concerns.insert(TrustAlert::Joined, 9);
    });
    assert_eq!(asked, (vec![joined], true));
    let copied = (laptop, TrustAlert::CopiedKey);
    let asked = asks(&|state| {
        let its = state.devices.get_mut(&laptop).unwrap();
        its.concerns.insert(TrustAlert::CopiedKey, 5);
    });
    assert_eq!(asked, (vec![copied, joined], false), "it can't say");
    let asked = asks(&|state| {
        let its = state.devices.get_mut(&laptop).unwrap();
        its.suspended = Some(Suspended {
            since_ms: 10,
            why: None,
        });
    });
    assert_eq!(asked, (vec![joined], false));
}

#[test]
fn only_an_app_beyond_doubt_may_answer() {
    let its = Members::new();
    for kind in [DeviceKind::Phone, DeviceKind::Script, DeviceKind::Computer] {
        let laptop = its.laptop;
        let edits = its.bench.edits(|state| {
            state.devices.get_mut(&laptop).unwrap().kind = kind;
        });
        edits.unwrap();
        assert!(its.gateway().index().may_answer.is_empty(), "{kind:?}");
    }
}

#[test]
fn each_answer_offered_is_one_the_gateway_takes() {
    for concern in [
        TrustAlert::Joined,
        TrustAlert::CopiedKey,
        TrustAlert::Outdated,
        TrustAlert::Unknown,
    ] {
        let offered = |its: &Members| {
            its.is_asked_about(its.worker.id, concern);
            let [question] = &its.gateway().index().questions[..] else {
                panic!("there's one");
            };
            question.answers.clone()
        };
        let all = offered(&Members::new());
        assert!(!all.is_empty());
        for answer in all {
            let its = Members::new();
            offered(&its);
            let (gateway, device) = (its.gateway(), its.worker.id);
            let by = its.caller(its.laptop);
            let answered = match answer {
                Answer::Settle => {
                    let asked = SettleQuestion {
                        device,
                        question: concern,
                        since_ms: Some(1),
                    };
                    at_once(super::settle_question(gateway, by, asked))
                }
                Answer::Suspend => {
                    at_once(super::suspend_device(gateway, by, SuspendDevice { device }))
                }
                Answer::Remove => {
                    at_once(super::remove_device(gateway, by, RemoveDevice { device }))
                }
                Answer::Update => {
                    assert_eq!(concern, TrustAlert::Outdated, "only an update ends that");
                    continue;
                }
                Answer::Unknown => panic!("nobody can answer that"),
            };
            answered.unwrap();
            let left = its.gateway().index().questions;
            assert_eq!(left, [], "{answer:?} is an answer to {concern:?}");
        }
    }
}
