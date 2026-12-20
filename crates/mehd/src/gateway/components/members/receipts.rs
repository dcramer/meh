use super::State;
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        kept::{KeptKind, keep, kept},
    },
};
use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const RECEIPT_KEYS: (&str, &str) = ("kept", "kind = 'receipt-key'");
const OWN: &str = "own";
const TWICE_ISNT_CHANCE: u32 = 2;

pub struct Receipts {
    key: hmac::Key,
    held: BTreeMap<DeviceId, Held>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Held {
    number: u64,
    given: String,
    shown: Option<String>,
    #[serde(default)]
    odd_in_a_row: u32,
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
            keep(step.tx(), KeptKind::Receipt, &device, Some(&held))?;
            step.change(move |its: &mut State| its.receipts.keep(device, held));
        }
        Ok(())
    }
}

impl Receipts {
    pub fn load(tx: &Tx) -> Result<Self> {
        let mut keys = kept::<String, String>(tx, KeptKind::ReceiptKey)?;
        let key = match keys.remove(OWN) {
            Some(key) => key,
            None => {
                let key = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
                keep(tx, KeptKind::ReceiptKey, &OWN, Some(&key))?;
                key
            }
        };
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()),
            held: kept(tx, KeptKind::Receipt)?,
        })
    }

    pub fn check(&self, device: DeviceId, shown: Option<&str>) -> Checked {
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
    keep(step.tx(), KeptKind::Receipt, &device, None::<&Held>)?;
    step.change(move |its: &mut State| drop(its.receipts.held.remove(&device)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{Keep, store::Store};

    struct Bench {
        folder: meh_testing::Folder,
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
            let folder = meh_testing::Folder::new();
            let store = Store::open(&folder.join("gateway.db")).unwrap();
            Self {
                receipts: opened(&store),
                store,
                folder,
                device: DeviceId::made_at(1),
            }
        }

        fn shows(&mut self, shown: Option<&str>) -> Checked {
            let checked = self.receipts.check(self.device, shown);
            if let Some(held) = checked.held.clone() {
                self.store
                    .keep(KeptKind::Receipt, &self.device, Some(&held))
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
        let backup = bench.store.copy(&bench.folder).unwrap();
        let has = bench.right(&has);
        let has = bench.right(&has);
        let path = bench.folder.join("restored.db");
        std::fs::write(&path, backup).unwrap();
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
