use super::{
    super::{
        pairing::takes,
        requests::{get_log, make_code, start_pairing, type_code},
    },
    Members,
    pairing::is_over,
    why,
};
use crate::{
    Gateway, Result, now_ms,
    test_harness::{at_once, code},
};
use meh_link::{
    api::{
        Hidden,
        members::{GetLog, MakeCode, RemoveDevice, StartPairing, TypeCode},
    },
    pairing::Joining,
    trust_alert::{Suspended, TrustAlert},
};

#[test]
fn a_code_is_told_or_it_isnt_made() {
    let its = Members::new();
    let asks = || {
        let caller = its.caller(its.laptop);
        at_once(make_code(its.gateway(), caller, MakeCode::default())).map(drop)
    };
    assert_eq!(its.bench.refused_at_each_write(asks), 1);
    let types = || {
        let code = Hidden("K7Q4M2".into());
        let caller = its.caller(its.laptop);
        at_once(type_code(
            its.gateway(),
            caller,
            TypeCode { code, device: None },
        ))
    };
    types().unwrap();
    types().unwrap();
    let said = "asked to add a device";
    assert_eq!(its.bench.audited(), [said; 3]);
}

#[test]
fn who_is_in_doubt_makes_and_takes_no_code() {
    let its = Members::new();
    its.is_asked_about(its.laptop, TrustAlert::CopiedKey);
    let before = its.bench.everything();
    let caller = || its.caller(its.laptop);
    let makes = at_once(make_code(its.gateway(), caller(), MakeCode::default()));
    assert!(why(makes.map(drop)).contains("this device itself"));
    let code = Hidden("K7Q4M2".into());
    let types = at_once(type_code(
        its.gateway(),
        caller(),
        TypeCode { code, device: None },
    ));
    assert!(why(types).contains("this device itself"));
    assert_eq!(its.bench.everything(), before);
}

#[test]
fn a_code_goes_with_any_device_that_goes() {
    let its = Members::new();
    let caller = its.caller(its.laptop);
    at_once(make_code(its.gateway(), caller, MakeCode::default())).unwrap();
    assert!(its.gateway().core().parts.members.holds().0);
    let (caller, device) = (its.caller(its.laptop), its.worker.id);
    let asked = RemoveDevice { device };
    at_once(super::remove_device(its.gateway(), caller, asked)).unwrap();
    assert!(!its.gateway().core().parts.members.holds().0);
}

fn starts_with_its_own(gateway: &Gateway) -> Result<()> {
    let asked = StartPairing {
        message: Joining::start(&code()).1,
        own_code: true,
    };
    at_once(start_pairing(gateway.clone(), asked)).map(drop)
}

#[test]
fn a_code_doesnt_count_while_who_opened_it_is_out() {
    let its = Members::new();
    let gateway = its.gateway();
    let by = its.laptop;
    let suspends = |suspended| {
        let edits = its.bench.edits(|state| {
            let laptop = state.devices.get_mut(&by).unwrap();
            laptop.suspended = suspended;
        });
        edits.unwrap();
    };
    let opens = || gateway.with(|core| takes(&mut core.view(), by, code(), None, now_ms()));
    let starts = || starts_with_its_own(&gateway);
    opens();
    starts().unwrap();
    suspends(Some(Suspended {
        since_ms: 1,
        why: None,
    }));
    opens();
    assert!(is_over(starts()));
    let removed = its.bench.edits(|state| state.remove_device(by));
    removed.unwrap();
    opens();
    assert!(is_over(starts()));
}

#[test]
fn a_code_doesnt_count_once_who_opened_it_may_be_a_copy() {
    let its = Members::new();
    let gateway = its.gateway();
    gateway.with(|core| takes(&mut core.view(), its.laptop, code(), None, now_ms()));
    starts_with_its_own(&gateway).unwrap();
    its.is_asked_about(its.laptop, TrustAlert::CopiedKey);
    assert!(is_over(starts_with_its_own(&gateway)));
}

#[test]
fn a_code_doesnt_count_once_admin_is_turned_off() {
    let its = Members::new();
    let gateway = its.gateway();
    gateway.with(|core| takes(&mut core.view(), its.laptop, code(), None, now_ms()));
    starts_with_its_own(&gateway).unwrap();
    its.bench
        .edits(|state| {
            state
                .devices
                .get_mut(&its.laptop)
                .unwrap()
                .turn(meh_link::api::Scope::Admin, false);
        })
        .unwrap();
    assert!(is_over(starts_with_its_own(&gateway)));
}

#[test]
fn the_log_is_read_a_page_at_a_time_and_none_is_missed() {
    let its = Members::new();
    let own = its.gateway().id();
    for at in 0..5 {
        let core = its.gateway();
        let core = core.core();
        core.store
            .audit(at, own, &format!("did {at}"), false)
            .unwrap();
    }
    let page = |limit, after| {
        let caller = its.caller(its.laptop);
        let asked = GetLog {
            limit: Some(limit),
            after,
        };
        at_once(get_log(its.gateway(), caller, asked)).unwrap()
    };
    let (mut all, mut after) = (vec![], None);
    loop {
        let page = page(2, after);
        its.gateway()
            .core()
            .store
            .audit(9, own, "did more", false)
            .unwrap();
        all.extend(page.items.into_iter().map(|it| it.what));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(all, ["did 4", "did 3", "did 2", "did 1", "did 0"]);
    assert_eq!(page(0, None).items, []);
}
