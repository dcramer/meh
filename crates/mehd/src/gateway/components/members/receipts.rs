use super::State;
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, set},
    },
};
use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::api::flags::Evidence;
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, net::IpAddr};

pub const RECEIPT_KEYS: (&str, &str) = ("kept", "kind = 'receipt-key'");
const OWN: &str = "own";
const TWICE_ISNT_CHANCE: u32 = 2;
const PLACES: usize = 2;

pub struct Receipts {
    key: hmac::Key,
    held: BTreeMap<DeviceId, Held>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SignedIn {
    from: IpAddr,
    at_ms: u64,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Held {
    number: u64,
    given: String,
    shown: Option<String>,
    #[serde(default)]
    odd_in_a_row: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    places: Vec<SignedIn>,
}

impl Held {
    fn signs_in(&mut self, from: IpAddr, at_ms: u64) {
        self.places.retain(|its| its.from != from);
        self.places.insert(0, SignedIn { from, at_ms });
        self.places.truncate(PLACES);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Odd {
    Replaced,
    NotOurs,
    Lost,
    TooOldToSay,
}

impl Odd {
    pub fn words(self) -> &'static str {
        match self {
            Self::Replaced => "a device showed a receipt that was replaced",
            Self::NotOurs => "a device showed a receipt that isn't this gateway's",
            Self::Lost => "a device that had a receipt has none",
            Self::TooOldToSay => "a device that had a receipt signed in with an older meh",
        }
    }
}

#[derive(Default)]
pub struct Checked {
    held: Option<Held>,
    pub odd: Option<(Odd, u32)>,
    pub is_copied: bool,
}

impl Checked {
    pub fn receipt(&self) -> Option<String> {
        Some(self.held.as_ref()?.given.clone())
    }

    pub fn keep(self, step: &mut Step, device: DeviceId) -> Result<()> {
        if let Some(held) = self.held {
            set(step.tx(), ValueKind::Receipt, &device, Some(&held))?;
            step.change(move |its: &mut State| its.receipts.keep(device, held));
        }
        Ok(())
    }
}

impl Receipts {
    pub fn load(tx: &Tx) -> Result<Self> {
        let mut keys = load_all::<String, String>(tx, ValueKind::ReceiptKey)?;
        let key = match keys.remove(OWN) {
            Some(key) => key,
            None => {
                let key = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
                set(tx, ValueKind::ReceiptKey, &OWN, Some(&key))?;
                key
            }
        };
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()),
            held: load_all(tx, ValueKind::Receipt)?,
        })
    }

    pub fn check(
        &self,
        device: DeviceId,
        shown: Option<&str>,
        from: Option<IpAddr>,
        now_ms: u64,
    ) -> Checked {
        let before = self.held.get(&device);
        let was_shown_one = before.is_some_and(|held| held.shown.is_some());
        let Some(shown) = shown else {
            let in_a_row = self.odd_in_a_row(device);
            return Checked {
                odd: was_shown_one.then_some((Odd::TooOldToSay, in_a_row)),
                ..Checked::default()
            };
        };
        let mut held = before.cloned().unwrap_or_default();
        let odd = match before {
            None => None,
            Some(_) if shown.is_empty() => was_shown_one.then_some(Odd::Lost),
            Some(before) => self.odd(device, before, shown),
        };
        if let Some(number) = self.number(device, shown) {
            held.number = held.number.max(number);
        }
        if let Some(from) = from {
            held.signs_in(from, now_ms);
        }
        held.shown = (!shown.is_empty()).then(|| shown.to_owned());
        held.number += 1;
        held.given = self.made(device, held.number);
        held.odd_in_a_row = match odd {
            Some(_) => held.odd_in_a_row + 1,
            None => 0,
        };
        Checked {
            odd: odd.map(|odd| (odd, held.odd_in_a_row)),
            is_copied: held.odd_in_a_row == TWICE_ISNT_CHANCE,
            held: Some(held),
        }
    }

    pub fn signed_in_from(&self, device: DeviceId) -> Vec<Evidence> {
        let held = self.held.get(&device);
        let places = held.into_iter().flat_map(|held| &held.places);
        let lines = places.map(|its| Evidence {
            name: its.from.to_string(),
            word: "Signed in".to_owned(),
            at_ms: Some(its.at_ms),
            text: vec![],
        });
        lines.collect()
    }

    pub fn odd_in_a_row(&self, device: DeviceId) -> u32 {
        self.held.get(&device).map_or(0, |held| held.odd_in_a_row)
    }

    #[cfg(test)]
    pub fn held(&self) -> BTreeMap<DeviceId, String> {
        let all = self.held.iter();
        all.map(|(device, held)| (*device, crate::gateway::base::db::json(held)))
            .collect()
    }

    fn keep(&mut self, device: DeviceId, held: Held) {
        self.held.insert(device, held);
    }

    fn odd(&self, device: DeviceId, before: &Held, shown: &str) -> Option<Odd> {
        if shown == before.given || before.shown.as_deref() == Some(shown) {
            return None;
        }
        match self.number(device, shown) {
            None => Some(Odd::NotOurs),
            Some(number) if number > before.number => None,
            Some(_) => Some(Odd::Replaced),
        }
    }

    fn made(&self, device: DeviceId, number: u64) -> String {
        let random = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>());
        let said = format!("{number}.{random}");
        let tag = hmac::sign(&self.key, format!("{device}.{said}").as_bytes());
        format!("{said}.{}", URL_SAFE_NO_PAD.encode(tag))
    }

    fn number(&self, device: DeviceId, receipt: &str) -> Option<u64> {
        let (said, tag) = receipt.rsplit_once('.')?;
        let tag = URL_SAFE_NO_PAD.decode(tag).ok()?;
        hmac::verify(&self.key, format!("{device}.{said}").as_bytes(), &tag).ok()?;
        said.split_once('.')?.0.parse().ok()
    }
}

pub fn forget(step: &mut Step, device: DeviceId) -> Result<()> {
    set(step.tx(), ValueKind::Receipt, &device, None::<&Held>)?;
    step.change(move |its: &mut State| drop(its.receipts.held.remove(&device)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{Keep, store::Store};

    struct Bench {
        folder: meh_testing::TestDir,
        store: Store,
        receipts: Receipts,
        device: DeviceId,
    }

    fn opened(store: &Store) -> Receipts {
        let tx = store.begin(Keep::ForSure).unwrap();
        let receipts = Receipts::load(&tx).unwrap();
        tx.commit().unwrap();
        receipts
    }

    impl Bench {
        fn new() -> Self {
            let folder = meh_testing::TestDir::new();
            let store = Store::open(&folder.join("gateway.db")).unwrap();
            Self {
                receipts: opened(&store),
                store,
                folder,
                device: DeviceId::made_at(1),
            }
        }

        fn shows(&mut self, shown: Option<&str>) -> Checked {
            let checked = self.receipts.check(self.device, shown, None, 1);
            if let Some(held) = checked.held.clone() {
                self.store
                    .set_value(ValueKind::Receipt, &self.device, Some(&held))
                    .unwrap();
                self.receipts.keep(self.device, held);
            }
            checked
        }

        fn right(&mut self, shown: &str) -> String {
            let checked = self.shows(Some(shown));
            assert_eq!(checked.odd, None, "{shown}");
            checked.receipt().unwrap()
        }

        fn odd(&mut self, shown: &str) -> (Odd, u32) {
            self.shows(Some(shown)).odd.unwrap()
        }
    }

    #[test]
    fn one_device_is_never_odd_whichever_answers_get_lost() {
        let mut bench = Bench::new();
        let _lost = bench.right("");
        let mut has = bench.right("");
        for round in 0..6 {
            for _ in 0..round {
                let _lost = bench.right(&has);
            }
            has = bench.right(&has);
        }
        bench.receipts = opened(&bench.store);
        bench.right(&has);
    }

    #[test]
    fn two_with_one_key_are_noticed_and_go_on_being() {
        let mut bench = Bench::new();
        let both = bench.right("");
        let both = bench.right(&both);
        let (mut one, mut other) = (bench.right(&both), bench.right(&both));
        assert_eq!(bench.odd(&one), (Odd::Replaced, 1));
        one = bench.receipts.held[&bench.device].given.clone();
        assert_eq!(bench.odd(&other), (Odd::Replaced, 2));
        other = bench.receipts.held[&bench.device].given.clone();
        assert_eq!(bench.odd(&one), (Odd::Replaced, 3));
        assert_eq!(bench.odd(&other), (Odd::Replaced, 4));
    }

    #[test]
    fn a_thief_who_leaves_the_receipt_out_is_noticed() {
        let mut bench = Bench::new();
        let checked = bench.shows(None);
        assert!(checked.odd.is_none() && checked.receipt().is_none());
        let first = bench.right("");
        let has = bench.right(&first);
        assert_eq!(bench.shows(None).odd, Some((Odd::TooOldToSay, 0)));
        let has = bench.right(&has);
        assert_eq!(bench.odd(""), (Odd::Lost, 1));
        assert_eq!(bench.odd(&has), (Odd::Replaced, 2));
    }

    #[test]
    fn the_last_two_addresses_are_kept_each_with_when_it_was_last_used() {
        let mut held = Held::default();
        let at = |last: u8| IpAddr::from([192, 0, 2, last]);
        for (from, at_ms) in [(at(1), 1), (at(2), 2), (at(1), 3)] {
            held.signs_in(from, at_ms);
        }
        let places = |held: &Held| {
            let all = held.places.iter().map(|its| (its.from, its.at_ms));
            all.collect::<Vec<_>>()
        };
        assert_eq!(places(&held), [(at(1), 3), (at(2), 2)]);
        held.signs_in(at(3), 4);
        assert_eq!(places(&held), [(at(3), 4), (at(1), 3)]);
    }

    #[test]
    fn a_false_alarm_is_over_at_the_next_sign_in() {
        let mut bench = Bench::new();
        let first = bench.right("");
        let has = bench.right(&first);
        bench.right(&has);
        let checked = bench.shows(Some(&first));
        assert_eq!(checked.odd, Some((Odd::Replaced, 1)), "from a backup");
        let next = bench.right(&checked.receipt().unwrap());
        bench.right(&next);
        assert_eq!(bench.odd("made.up"), (Odd::NotOurs, 1));
    }

    #[test]
    fn a_gateway_from_a_backup_knows_its_later_receipts() {
        let mut bench = Bench::new();
        let first = bench.right("");
        let has = bench.right(&first);
        let path = bench.folder.join("restored.db");
        bench.store.copy(&path).unwrap();
        let has = bench.right(&has);
        let has = bench.right(&has);
        bench.store = Store::open(&path).unwrap();
        bench.receipts = opened(&bench.store);
        let next = bench.right(&has);
        bench.right(&next);
        assert_eq!(bench.odd(&first).0, Odd::Replaced);
        let another = DeviceId::made_at(2);
        assert_eq!(
            bench.receipts.number(another, &next),
            None,
            "it's one device's"
        );
    }
}
