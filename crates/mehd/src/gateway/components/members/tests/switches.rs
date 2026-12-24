use super::*;
use crate::gateway::{bench::Adds, components::members::requests::turn_scope};
use meh_link::{
    api::members::TurnScope,
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};

fn joins(gateway: &Gateway, at: u64, kind: DeviceKind) -> DeviceId {
    let device = Introduction {
        id: DeviceId::made_at(at),
        key: DeviceKey::generate().public(),
        name: format!("{kind:?}").to_lowercase(),
        kind,
    };
    let id = device.id;
    gateway.set(Adds::Device { device }).unwrap();
    id
}

#[tokio::test]
async fn an_app_turns_off_what_a_client_may_do_and_the_log_says_so() {
    let its = Members::new();
    let gateway = its.gateway();
    let phone = joins(&gateway, 20, DeviceKind::Phone);
    let script = joins(&gateway, 21, DeviceKind::Script);
    let turns = |device, scope, on| {
        let asked = TurnScope { device, scope, on };
        turn_scope(gateway.clone(), its.caller(its.laptop), asked)
    };
    let may = |device, scope| gateway.lets_in(device, &[scope]).is_ok();
    for on in [false, false, true, true] {
        turns(phone, Scope::Manage, on).await.unwrap();
        assert_eq!(may(phone, Scope::Manage), on);
        assert_eq!(gateway.index().device(phone).has_off(Scope::Manage), !on);
        let after = its.bench.opened_again();
        let is_kept = after.lets_in(phone, &[Scope::Manage]).is_ok();
        assert_eq!(is_kept, on, "also after a restart");
        assert!(may(phone, Scope::Operate) && may(script, Scope::Manage));
    }
    turns(script, Scope::Admin, false).await.unwrap();
    assert!(!may(script, Scope::Admin) && may(script, Scope::Manage));
    let log = [
        "turned manage off for phone",
        "turned manage on for phone",
        "turned admin off for script",
    ];
    assert_eq!(its.bench.audited(), log);

    for (device, scope) in [
        (phone, Scope::Read),
        (phone, Scope::Admin),
        (script, Scope::Read),
        (script, Scope::Member),
        (its.laptop, Scope::Admin),
        (its.worker.id, Scope::Work),
        (gateway.id(), Scope::Admin),
    ] {
        let refused = turns(device, scope, false).await.unwrap_err();
        let refused = refused.to_string();
        assert!(refused.contains("can't be changed"), "{refused}");
    }
    its.is_asked_about(its.laptop, Concern::Joined);
    let refused = turns(phone, Scope::Manage, false).await.unwrap_err();
    assert!(refused.to_string().contains("this device itself"));
    assert!(may(phone, Scope::Manage));
}

#[test]
fn a_name_that_only_a_newer_gateway_knows_stays() {
    let its = Members::new();
    let phone = joins(&its.gateway(), 20, DeviceKind::Phone);
    let edits = its.bench.edits(|state| {
        let phone = state.devices.get_mut(&phone).unwrap();
        phone.turn(Scope::Manage, false);
        phone.may.as_mut().unwrap().insert("later".to_owned());
    });
    edits.unwrap();
    let index = its.bench.opened_again().index();
    let mut device = index.state.devices[&phone].clone();
    device.turn(Scope::Manage, true);
    let all = ["read", "operate", "manage", "later"].map(str::to_owned);
    assert_eq!(device.may, Some(all.into()));
}
