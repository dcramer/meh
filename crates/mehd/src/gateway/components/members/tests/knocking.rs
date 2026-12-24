use super::{
    super::requests::{knock, start_pairing, turn_away, type_code},
    Members, why,
};
use crate::{
    gateway::{
        GatewayError,
        bench::{at_once, code},
        together::devices::finish_pairing,
    },
    now_ms,
};
use meh_link::{
    api::{
        Hidden, Index,
        members::{FinishPairing, Knock, Knocked, StartPairing, TurnAway, TypeCode},
    },
    concern::Concern,
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction, Joining, PairError},
};
use meh_proto::id::DeviceId;

const SOON_MS: u64 = 60 * 1000;

impl Members {
    fn knocks(&self, device: DeviceId, name: &str) -> Knocked {
        let asked = Knock {
            device,
            name: name.into(),
        };
        at_once(knock(self.gateway(), asked)).unwrap()
    }

    fn waiting(&self) -> Vec<(String, u32)> {
        let Index { waiting, .. } = self.gateway().index();
        let all = waiting.into_iter();
        all.map(|it| (it.name, it.typed_wrong)).collect()
    }

    fn types(&self, typed: &str, device: DeviceId) {
        let asked = TypeCode {
            code: Hidden(typed.into()),
            device: Some(device),
        };
        let caller = self.caller(self.laptop);
        at_once(type_code(self.gateway(), caller, asked)).unwrap();
    }

    fn comes_in(&self, device: DeviceId, shown: &Code) -> Result<(), GatewayError> {
        let introduction = Introduction {
            id: device,
            key: DeviceKey::generate().public(),
            name: "MacBook".into(),
            kind: DeviceKind::App,
        };
        let (joining, message) = Joining::start(shown);
        let asked = StartPairing {
            message,
            own_code: true,
        };
        let started = at_once(start_pairing(self.gateway(), asked))?;
        let seen = self.gateway().certificate().fingerprint();
        let (_, confirmation) = joining.prove(&started.message, seen, &introduction)?;
        let asked = FinishPairing {
            pairing: started.pairing,
            introduction,
            confirmation,
            machine: None,
        };
        at_once(finish_pairing(self.gateway(), asked)).map(drop)
    }
}

#[test]
fn who_knocks_is_shown_once_and_until_it_stops() {
    let its = Members::new();
    let mac = DeviceId::made_at(1);
    for _ in 0..2 {
        assert_eq!(its.knocks(mac, " Mac\nBook "), Knocked::Heard);
    }
    assert_eq!(its.waiting(), [("MacBook".into(), 0)]);
    its.gateway().tick(now_ms());
    assert_eq!(its.waiting().len(), 1);
    its.gateway().tick(now_ms() + SOON_MS);
    assert_eq!(its.waiting(), []);
}

#[test]
fn only_a_few_wait_at_once_and_no_name_is_long() {
    let its = Members::new();
    for at in 1..9 {
        its.knocks(DeviceId::made_at(at), &"M".repeat(500));
    }
    let waiting = its.waiting();
    assert_eq!(waiting.len(), 3);
    assert!(waiting.iter().all(|(name, _)| name.len() == 64));
}

#[test]
fn the_right_code_lets_it_in_and_a_wrong_one_says_so_and_can_be_typed_again() {
    let its = Members::new();
    let (mac, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
    its.knocks(mac, "MacBook");
    its.knocks(other, "ThinkPad");
    its.types("AAAAAA", mac);
    let is_wrong = |answer| {
        let refused = GatewayError::Pairing(PairError::Mismatch);
        matches!(answer, Err(why) if format!("{why:?}") == format!("{refused:?}"))
    };
    assert!(is_wrong(its.comes_in(other, &"BBBBBB".parse().unwrap())));
    assert_eq!(
        its.waiting(),
        [("MacBook".into(), 0), ("ThinkPad".into(), 0)],
        "nobody typed anything for that one"
    );
    assert!(is_wrong(its.comes_in(mac, &code())));
    assert_eq!(its.waiting()[0], ("MacBook".into(), 1));

    its.types("K7Q4M2", mac);
    its.comes_in(mac, &code()).unwrap();
    assert_eq!(its.waiting(), [("ThinkPad".into(), 0)]);
    assert!(its.is_there(mac));
    assert_eq!(its.knocks(mac, "MacBook"), Knocked::Heard);
    assert_eq!(its.waiting().len(), 1, "it knocked just before it heard");
}

#[test]
fn who_is_turned_away_is_gone_and_nobody_can_knock_for_a_while() {
    let its = Members::new();
    let (mac, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
    its.knocks(mac, "MacBook");
    let turns = |device| {
        let caller = its.caller(its.laptop);
        at_once(turn_away(its.gateway(), caller, TurnAway { device }))
    };
    turns(other).unwrap();
    assert_eq!(its.waiting().len(), 1, "that one isn't there");
    turns(mac).unwrap();
    assert_eq!(its.waiting(), []);
    assert_eq!(its.knocks(mac, "MacBook"), Knocked::TurnedAway);
    assert_eq!(its.knocks(other, "MacBook"), Knocked::TurnedAway);
    assert_eq!(its.bench.audited(), ["turned away MacBook"]);
}

#[test]
fn who_is_in_doubt_turns_nobody_away() {
    let its = Members::new();
    let device = DeviceId::made_at(1);
    its.knocks(device, "MacBook");
    its.is_asked_about(its.laptop, Concern::CopiedKey);
    let caller = its.caller(its.laptop);
    let refused = at_once(turn_away(its.gateway(), caller, TurnAway { device }));
    assert!(why(refused).contains("this device itself"));
    assert_eq!(its.waiting().len(), 1);
}
