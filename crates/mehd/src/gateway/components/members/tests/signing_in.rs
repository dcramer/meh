use super::{super::sign_in, home::at_once};
use crate::gateway::{
    Gateway, GatewayError, Result,
    bench::{Bench, allow_writes},
    changes::Op,
    shared::access::Moving,
};
use meh_link::{
    api::{
        Hidden,
        members::{SignIn, Token},
        proof_of_key,
    },
    concern::Concern,
    keys::{DeviceKey, Purpose},
    pairing::{Bytes, DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;

struct Member {
    bench: Bench,
    id: DeviceId,
    key: DeviceKey,
}

impl Member {
    fn new() -> Self {
        let (bench, id, key) = (Bench::new(), DeviceId::made_at(2), DeviceKey::generate());
        let device = Introduction {
            id,
            key: key.public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        bench.gateway.set(Op::Device { device }).unwrap();
        Self { bench, id, key }
    }

    fn gateway(&self) -> &Gateway {
        &self.bench.gateway
    }

    fn says(&self, receipt: &str) -> SignIn {
        let challenge = self.gateway().with(|core| core.view().challenge());
        let proof = proof_of_key(self.gateway().id(), &challenge);
        SignIn {
            device: self.id,
            signature: Bytes(self.key.sign(Purpose::SignIn, &proof)),
            challenge,
            receipt: Some(Hidden(receipt.into())),
        }
    }

    fn signs_in(&self, receipt: &str) -> Result<Token> {
        at_once(sign_in(self.gateway().clone(), self.says(receipt)))
    }

    fn right(&self, receipt: &str) -> String {
        self.signs_in(receipt).unwrap().receipt.unwrap().0
    }

    fn is_in(&self, token: &Token) -> bool {
        self.gateway().who_has(&token.token.0).is_ok()
    }

    fn is_asked_about(&self) -> bool {
        let devices = self.gateway().index().state.devices;
        devices[&self.id].concerns.contains_key(&Concern::CopiedKey)
    }

    fn whose_copy_showed_one_old_receipt() -> (Self, String) {
        let member = Self::new();
        let first = member.right("");
        let copied = member.right(&first);
        member.right(&copied);
        member.right(&first);
        assert!(!member.is_asked_about(), "once can be chance");
        (member, copied)
    }
}

#[test]
fn a_full_disk_locks_nobody_out() {
    let member = Member::new();
    let has = member.right("");
    let before = member.bench.everything();
    let database = member.bench.refuse_write(1);
    for _ in 0..3 {
        let token = member.signs_in(&has).unwrap();
        assert!(member.is_in(&token));
        assert_eq!(token.receipt, None, "it keeps the one it has");
        assert_eq!(member.gateway().odd_sign_ins(member.id), 0);
    }
    allow_writes(&database);
    assert_eq!(member.bench.everything(), before);
    let next = member.right(&has);
    member.right(&next);
    assert_eq!(member.gateway().odd_sign_ins(member.id), 0);
}

#[test]
fn a_gateway_that_moves_still_says_who_you_are() {
    let member = Member::new();
    let mut has = String::new();
    for moving in [
        Moving::To("desk".into()),
        Moving::Taking,
        Moving::From(member.id),
        Moving::No,
    ] {
        member.gateway().core().access.moves(moving);
        let token = member.signs_in(&has).unwrap();
        assert!(member.is_in(&token));
        has = token.receipt.unwrap().0;
    }
    assert_eq!(member.gateway().odd_sign_ins(member.id), 0);
}

#[test]
fn a_receipt_and_the_question_it_leads_to_are_saved_at_once_or_not_at_all() {
    let writes = ["its receipt", "the question", "a line in the log"];
    for number in 1..=writes.len() {
        let (member, copied) = Member::whose_copy_showed_one_old_receipt();
        let before = member.bench.everything();
        let database = member.bench.refuse_write(number);
        let token = member.signs_in(&copied).unwrap();
        assert!(member.is_in(&token) && token.receipt.is_none());
        allow_writes(&database);
        assert_eq!(member.bench.everything(), before);
        assert!(!member.is_asked_about());

        assert!(member.signs_in(&copied).unwrap().receipt.is_some());
        assert!(member.is_asked_about(), "it's noticed the next time");
        assert_eq!(member.bench.audited(), ["used a key that's in two places"]);
        assert_eq!(member.bench.after_a_restart(), member.bench.shown());
        let again = member.bench.opened_again();
        assert_eq!(again.odd_sign_ins(member.id), 2);
        member.signs_in(&copied).unwrap();
        assert_eq!(member.bench.audited().len(), 1, "it's asked once");
    }
}

#[test]
fn what_was_said_once_lets_nobody_in_again() {
    let member = Member::new();
    let says = member.says("");
    at_once(sign_in(member.gateway().clone(), says.clone())).unwrap();
    let before = member.bench.everything();
    let again = at_once(sign_in(member.gateway().clone(), says));
    assert!(matches!(again, Err(GatewayError::SignedOut)));
    assert_eq!(member.bench.everything(), before);
}

#[test]
fn nothing_secret_shows_when_its_written_out() {
    let member = Member::new();
    let receipt = member.right("");
    let says = member.says(&receipt);
    let token = member.signs_in(&receipt).unwrap();
    let shown = format!("{says:?} {token:?}");
    for secret in [&receipt, &token.token.0, &token.receipt.as_ref().unwrap().0] {
        assert!(!shown.contains(secret), "{shown}");
    }
}
