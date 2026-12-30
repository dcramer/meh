use super::*;
use crate::{components::members::requests::turn_scope, test_harness::joins};
use meh_link::{api::members::TurnScope, pairing::DeviceKind};

#[tokio::test]
async fn an_admin_turns_scopes_for_any_other_client_and_the_log_says_so() {
    let its = Members::new();
    let gateway = its.gateway();
    let phone = joins(&gateway, 20, "phone", DeviceKind::Phone);
    let script = joins(&gateway, 21, "script", DeviceKind::Script);
    let other_app = joins(&gateway, 22, "macbook", DeviceKind::App);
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
    turns(phone, Scope::Admin, true).await.unwrap();
    assert!(may(phone, Scope::Admin));
    assert!(gateway.index().may_answer.contains(&phone));
    turns(other_app, Scope::Admin, false).await.unwrap();
    assert!(!may(other_app, Scope::Admin));
    assert!(!gateway.index().may_answer.contains(&other_app));
    turns(script, Scope::Admin, false).await.unwrap();
    assert!(!may(script, Scope::Admin) && may(script, Scope::Manage));
    let log = [
        "turned manage off for phone",
        "turned manage on for phone",
        "turned admin on for phone",
        "turned admin off for macbook",
        "turned admin off for script",
    ];
    assert_eq!(its.bench.audited(), log);

    let self_refused = turns(its.laptop, Scope::Admin, false).await.unwrap_err();
    assert!(
        self_refused.to_string().contains("itself"),
        "{self_refused}"
    );

    for (device, scope) in [
        (phone, Scope::Read),
        (script, Scope::Read),
        (script, Scope::Member),
        (its.worker.id, Scope::Work),
        (gateway.id(), Scope::Admin),
    ] {
        let refused = turns(device, scope, false).await.unwrap_err();
        let refused = refused.to_string();
        assert!(
            refused.contains("can't be changed") || refused.contains("your gateway"),
            "{refused}"
        );
    }

    turns(script, Scope::Admin, true).await.unwrap();
    its.is_asked_about(other_app, TrustAlert::Joined);
    let script_settles = settle_question(
        gateway.clone(),
        its.caller(script),
        SettleQuestion {
            device: other_app,
            question: TrustAlert::Joined,
            since_ms: None,
        },
    )
    .await
    .unwrap_err();
    assert!(
        script_settles.to_string().contains("trusted app or phone"),
        "{script_settles}"
    );
    settle_question(
        gateway.clone(),
        its.caller(phone),
        SettleQuestion {
            device: other_app,
            question: TrustAlert::Joined,
            since_ms: None,
        },
    )
    .await
    .unwrap();

    its.is_asked_about(its.laptop, TrustAlert::Joined);
    let refused = turns(phone, Scope::Manage, false).await.unwrap_err();
    assert!(refused.to_string().contains("this device itself"));
    assert!(may(phone, Scope::Manage));
}

#[test]
fn a_name_that_only_a_newer_gateway_knows_stays() {
    let its = Members::new();
    let phone = joins(&its.gateway(), 20, "phone", DeviceKind::Phone);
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
