use super::*;
use meh_link::{
    api::{
        devices::FollowNews,
        gateway_migration::{CancelMove, MoveGateway},
    },
    keys::DeviceKey,
    shared::Device,
    trust_alert::{Suspended, TrustAlert},
};
use std::collections::BTreeSet;

const KINDS: [DeviceKind; 4] = [
    DeviceKind::App,
    DeviceKind::Script,
    DeviceKind::Phone,
    DeviceKind::Computer,
];

struct Settings(State);

impl Settings {
    fn joins(&mut self, kind: DeviceKind) -> DeviceId {
        let id = DeviceId::made_at(1);
        let device = Device::new("one".into(), kind, DeviceKey::generate().public());
        self.0.devices.insert(id, device);
        id
    }

    fn device(&mut self, id: DeviceId) -> &mut Device {
        self.0.devices.get_mut(&id).unwrap()
    }
}

fn a_gateway() -> (Settings, Access) {
    let mut settings = Settings(State::default());
    let own = settings.joins(DeviceKind::Computer);
    let is = Identity {
        gateway: own,
        key: settings.device(own).key,
        name: "desk".into(),
        certificate: [7; 32],
    };
    (settings, Access::new(is, Challenges::new().unwrap()))
}

fn has(access: &Access, settings: &State, device: DeviceId) -> Vec<&'static str> {
    let has = |scope: &&Scope| access.may(settings, device, &[**scope]).is_ok();
    Scope::ALL.iter().filter(has).map(|it| it.name()).collect()
}

fn why<T>(refused: Result<T>) -> String {
    refused.err().expect("it's refused").to_string()
}

#[test]
fn what_each_kind_of_device_may() {
    let (mut settings, access) = a_gateway();
    let [app, script, phone, worker] = KINDS.map(|kind| settings.joins(kind));
    let unknown = settings.joins(DeviceKind::Unknown);
    for (device, scopes) in [
        (
            app,
            &[
                "read", "operate", "manage", "admin", "app", "install", "member",
            ][..],
        ),
        (
            script,
            &["read", "operate", "manage", "admin", "app", "member"],
        ),
        (phone, &["read", "operate", "manage", "member"]),
        (worker, &["work", "member"]),
        (unknown, &[]),
        (
            access.own(),
            &[
                "read", "operate", "manage", "admin", "work", "app", "install", "member",
            ],
        ),
    ] {
        assert_eq!(has(&access, &settings.0, device), scopes);
    }
    let stranger = access.may(&settings.0, DeviceId::made_at(1), &[Scope::Member]);
    assert!(matches!(stranger, Err(GatewayError::NotPaired)));
}

#[test]
fn a_caller_is_who_was_let_in() {
    let (mut settings, access) = a_gateway();
    let phone = settings.joins(DeviceKind::Phone);
    let either = [Scope::Admin, Scope::Operate];
    let caller = access.admits_client(&settings.0, phone, &either).unwrap();
    assert_eq!(caller.device(), phone);
}

#[test]
fn the_gate_comes_before_being_suspended_and_that_before_the_scope() {
    let (mut settings, mut access) = a_gateway();
    let worker = settings.joins(DeviceKind::Computer);
    settings.device(worker).suspended = Some(Suspended {
        since_ms: 1,
        why: None,
    });
    access.moves(Moving::Taking);
    let asks = |access: &Access, settings: &Settings| {
        let asked = access.admits(&settings.0, worker, &[Scope::Admin]);
        asked.expect_err("it's refused")
    };
    assert!(matches!(asks(&access, &settings), GatewayError::Moving(_)));
    access.moves(Moving::No);
    assert!(matches!(asks(&access, &settings), GatewayError::Suspended));
    settings.device(worker).suspended = None;
    assert!(matches!(asks(&access, &settings), GatewayError::Worker(_)));
}

#[test]
fn while_it_moves_only_workers_links_and_the_gateway_before_get_in() {
    let (mut settings, mut access) = a_gateway();
    let those = KINDS.map(|kind| settings.joins(kind));
    let [app, _, _, worker] = those;
    let is_in = |access: &Access, device, scope| {
        let admitted = access.admits(&settings.0, device, &[scope]);
        admitted.is_ok()
    };
    access.moves(Moving::To("laptop".into()));
    assert!(is_in(&access, worker, Scope::Work));
    assert!(!is_in(&access, worker, Scope::Member));
    assert!(!is_in(&access, app, Scope::Read));
    let [script, phone] = [1, 2].map(|at| those[at]);
    for (device, may) in [(app, true), (script, true), (phone, false), (worker, false)] {
        let cancels = access.admits_to::<CancelMove>(&settings.0, Authenticated(device));
        assert_eq!(cancels.is_ok(), may);
        let follows = access.admits_to::<FollowNews>(&settings.0, Authenticated(device));
        assert_eq!(follows.is_ok(), may);
    }
    let moves = access.admits_to::<MoveGateway>(&settings.0, Authenticated(app));
    assert!(matches!(moves, Err(GatewayError::Moving(_))));
    access.moves(Moving::From(app));
    assert!(is_in(&access, app, Scope::Read));
    assert!(!is_in(&access, worker, Scope::Work));
    access.moves(Moving::Taking);
    assert!(!is_in(&access, app, Scope::Read));
    assert!(why(access.is_the_gateway()).contains("desk"));
}

#[test]
fn an_app_it_doesnt_know_tries_again_until_a_move_is_settled() {
    let (settings, mut access) = a_gateway();
    let signs_in = |access: &mut Access| {
        let says = SignIn {
            device: DeviceId::made_at(9),
            challenge: access.challenge(),
            signature: Bytes(vec![0; 64]),
            receipt: None,
        };
        access.is_who_it_says(&settings.0, &says).unwrap_err()
    };
    for moving in [Moving::Taking, Moving::From(DeviceId::made_at(8))] {
        access.moves(moving);
        assert!(matches!(signs_in(&mut access), GatewayError::Moving(_)));
    }
    access.moves(Moving::No);
    assert!(matches!(signs_in(&mut access), GatewayError::NotPaired));
}

#[test]
fn a_ticket_is_for_one_gateway_and_one_move() {
    let (mut settings, mut access) = a_gateway();
    let app = settings.joins(DeviceKind::App);
    let [before, another] = [1, 2].map(DeviceId::made_at);
    let first = access.expect(app, before);
    let ticket = access.expect(app, before);
    assert!(!access.expects(&first), "the last one asked for counts");
    assert!(access.begins_to_arrive(before, &first).is_err());
    assert!(access.expects(&ticket));
    assert!(access.begins_to_arrive(another, &ticket).is_err());
    assert!(!access.expects(&ticket), "it was used");
    access.is_the_gateway().unwrap();

    let ticket = access.expect(app, before);
    access.ends_for_who_is_out(&settings.0);
    assert!(access.expects(&ticket));
    settings.0.devices.remove(&app);
    access.ends_for_who_is_out(&settings.0);
    assert!(!access.expects(&ticket), "who asked for it was removed");
    let app = settings.joins(DeviceKind::App);
    let ticket = access.expect(app, before);
    access.begins_to_arrive(before, &ticket).unwrap();
    settings.device(app).concerns = [(TrustAlert::Joined, 1)].into();
    access.ends_for_who_is_out(&settings.0);
    assert!(access.takes_from(before, &ticket).is_err(), "also halfway");
    settings.device(app).concerns.clear();

    let ticket = access.expect(app, before);
    settings.device(app).turn(Scope::Admin, false);
    access.ends_for_who_is_out(&settings.0);
    assert!(!access.expects(&ticket), "admin was turned off");
    settings.device(app).turn(Scope::Admin, true);

    let ticket = access.expect(app, before);
    assert!(access.takes_from(before, &ticket).is_err(), "nothing came");
    access.begins_to_arrive(before, &ticket).unwrap();
    assert!(!access.expects(&ticket), "one at a time");
    access.arrives_no_more(&ticket);
    assert!(access.expects(&ticket), "it can be sent again");
    access.begins_to_arrive(before, &ticket).unwrap();
    access.takes_from(before, &ticket).unwrap();
    assert!(matches!(access.moving(), Moving::Taking));
    let again = access.takes_from(before, &ticket);
    assert!(matches!(again, Err(GatewayError::Moving(_))));
}

#[test]
fn one_in_doubt_and_the_gateway_itself_are_told_so() {
    let (mut settings, access) = a_gateway();
    let app = settings.joins(DeviceKind::App);
    access.beyond_doubt(&settings.0, app).unwrap();
    access.not_the_gateway(app).unwrap();
    not_itself(access.own(), app).unwrap();

    settings.device(app).concerns = [(TrustAlert::Joined, 1)].into();
    let alone = why(access.beyond_doubt(&settings.0, app));
    assert!(alone.contains("this device itself"), "{alone}");
    assert!(!alone.contains("Review this alert"), "nobody can: {alone}");
    let phone = settings.joins(DeviceKind::Phone);
    settings.device(phone).name = "pocket".into();
    assert_eq!(why(access.beyond_doubt(&settings.0, app)), alone);
    for name in ["laptop", "desktop"] {
        let other = settings.joins(DeviceKind::App);
        settings.device(other).name = name.into();
    }
    let doubted = why(access.beyond_doubt(&settings.0, app));
    for step in ["in meh on desktop or laptop.", "remove with each name"] {
        assert!(doubted.contains(step), "{doubted}");
    }
    let gone = DeviceId::made_at(1);
    assert!(access.beyond_doubt(&settings.0, gone).is_err());
    settings.device(access.own()).concerns = [(TrustAlert::Joined, 1)].into();
    let own = access.beyond_doubt(&settings.0, access.own());
    own.expect("whoever is at the gateway is you");
    assert!(why(access.not_the_gateway(access.own())).contains("your gateway"));
    assert!(why(not_itself(app, app)).contains("itself"));
}

#[test]
fn a_device_that_keeps_signing_in_keeps_its_newest_tokens() {
    let (mut settings, mut access) = a_gateway();
    let device = settings.joins(DeviceKind::App);
    let other = DeviceId::made_at(9);
    access.gives(other, "other".into());
    for at in 0..=MOST_TOKENS {
        access.gives(device, format!("token {at}"));
    }
    assert!(access.who_has(&settings.0, "token 0").is_err());
    for token in ["token 1", &format!("token {MOST_TOKENS}"), "other"] {
        access.who_has(&settings.0, token).unwrap();
    }
}

#[test]
fn whats_turned_off_is_refused_until_its_on_again() {
    let (mut settings, access) = a_gateway();
    let [app, script, phone, worker] = KINDS.map(|kind| settings.joins(kind));
    for (device, off, left) in [
        (phone, Scope::Manage, &["read", "operate", "member"][..]),
        (
            app,
            Scope::Admin,
            &["read", "operate", "manage", "install", "member"],
        ),
        (
            script,
            Scope::Operate,
            &["read", "manage", "admin", "app", "member"],
        ),
        (
            script,
            Scope::Admin,
            &["read", "operate", "manage", "member"],
        ),
    ] {
        settings.device(device).turn(off, false);
        assert_eq!(has(&access, &settings.0, device), left);
        let refused = why(access.may(&settings.0, device, &[off]));
        assert_eq!(refused, TURNED_OFF);
        let either = [off, Scope::Read];
        access.may(&settings.0, device, &either).unwrap();
        settings.device(device).turn(off, true);
        assert_eq!(settings.device(device).may, None, "as usual again");
        access.may(&settings.0, device, &[off]).unwrap();
    }
    let phone_admin = why(access.may(&settings.0, phone, &[Scope::Admin]));
    assert_eq!(phone_admin, TURNED_OFF);
    settings.device(phone).turn(Scope::Admin, true);
    access.may(&settings.0, phone, &[Scope::Admin]).unwrap();
    access.may(&settings.0, phone, &[Scope::App]).unwrap();
    settings.device(phone).turn(Scope::Admin, false);
    assert_eq!(
        settings.device(phone).may,
        None,
        "phone defaults back to admin off"
    );
    for (device, scope) in [
        (worker, Scope::Work),
        (access.own(), Scope::Admin),
        (app, Scope::Member),
        (phone, Scope::Member),
        (script, Scope::Member),
    ] {
        settings.device(device).may = Some(BTreeSet::new());
        let may = access.may(&settings.0, device, &[scope]);
        may.expect("a list says nothing about fixed scopes");
    }
    let from_before = ["read", "operate"].map(str::to_owned);
    settings.device(script).may = Some(from_before.into());
    let left = ["read", "operate", "member"];
    assert_eq!(
        has(&access, &settings.0, script),
        left,
        "nothing it wasn't given"
    );
}

#[test]
fn turning_something_off_ends_what_that_device_follows() {
    let (mut settings, mut access) = a_gateway();
    let [_, script, phone, _] = KINDS.map(|kind| settings.joins(kind));
    for (device, token) in [(script, "script"), (phone, "phone")] {
        access.gives(device, token.into());
    }
    let mut follows = |settings: &Settings, token| {
        let (_, session) = access.who_has(&settings.0, token).unwrap();
        session
    };
    let [its, others] = ["phone", "script"].map(|token| follows(&settings, token));
    settings.device(phone).turn(Scope::Manage, false);
    access.ends_for_who_is_out(&settings.0);
    assert!(its.has_changed().unwrap());
    assert!(!others.has_changed().unwrap());

    let (_, again) = access.who_has(&settings.0, "phone").unwrap();
    access.ends_for_who_is_out(&settings.0);
    settings.device(phone).turn(Scope::Manage, true);
    access.ends_for_who_is_out(&settings.0);
    assert!(!again.has_changed().unwrap(), "it may do more, not less");
}
