use super::store::{Store, StoreError};
use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KIND: &str = "receipt";
const KEY_KIND: &str = "receipt-key";
const OWN: &str = "own";

pub struct Receipts {
    key: hmac::Key,
    held: BTreeMap<DeviceId, Held>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Held {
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

#[derive(Debug, Default, PartialEq)]
pub struct Checked {
    pub receipt: Option<String>,
    pub odd: Option<(Odd, u32)>,
}

impl Receipts {
    pub fn open(store: &Store) -> Result<Self, StoreError> {
        let mut keys = store.kept::<String, String>(KEY_KIND)?;
        let key = match keys.remove(OWN) {
            Some(key) => key,
            None => {
                let key = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
                store.keep(KEY_KIND, &OWN, Some(&key))?;
                key
            }
        };
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()),
            held: store.kept(KIND)?,
        })
    }

    pub fn check(
        &mut self,
        store: &Store,
        device: DeviceId,
        shown: Option<&str>,
    ) -> Result<Checked, StoreError> {
        let before = self.held.get(&device);
        let was_shown_one = before.is_some_and(|held| held.shown.is_some());
        let Some(shown) = shown else {
            if !was_shown_one {
                return Ok(Checked::default());
            }
            let mut held = before.cloned().unwrap_or_default();
            held.odd_in_a_row += 1;
            let odd = Some((Odd::TooOldToSay, held.odd_in_a_row));
            self.put(store, device, held)?;
            return Ok(Checked { receipt: None, odd });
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
        if !shown.is_empty() {
            held.shown = Some(shown.to_owned());
        }
        held.number += 1;
        held.given = self.made(device, held.number);
        held.odd_in_a_row = match odd {
            Some(_) => held.odd_in_a_row + 1,
            None => 0,
        };
        let checked = Checked {
            receipt: Some(held.given.clone()),
            odd: odd.map(|odd| (odd, held.odd_in_a_row)),
        };
        self.put(store, device, held)?;
        Ok(checked)
    }

    pub fn odd_in_a_row(&self, device: DeviceId) -> u32 {
        self.held.get(&device).map_or(0, |held| held.odd_in_a_row)
    }

    pub fn forget(&mut self, store: &Store, device: DeviceId) -> Result<(), StoreError> {
        match self.held.remove(&device) {
            Some(_) => store.keep(KIND, &device, None::<&Held>),
            None => Ok(()),
        }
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

    fn put(&mut self, store: &Store, device: DeviceId, held: Held) -> Result<(), StoreError> {
        store.keep(KIND, &device, Some(&held))?;
        self.held.insert(device, held);
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Bench {
        folder: PathBuf,
        store: Store,
        receipts: Receipts,
        device: DeviceId,
    }

    impl Bench {
        fn new() -> Self {
            let folder =
                std::env::temp_dir().join(format!("meh-receipts-{}", rand::random::<u64>()));
            std::fs::create_dir(&folder).unwrap();
            let store = Store::open(&folder.join("gateway.db")).unwrap();
            Self {
                receipts: Receipts::open(&store).unwrap(),
                store,
                folder,
                device: DeviceId::made_at(1),
            }
        }

        fn shows(&mut self, shown: Option<&str>) -> Checked {
            self.receipts
                .check(&self.store, self.device, shown)
                .unwrap()
        }

        fn right(&mut self, shown: &str) -> String {
            let checked = self.shows(Some(shown));
            assert_eq!(checked.odd, None, "{shown}");
            checked.receipt.unwrap()
        }

        fn odd(&mut self, shown: &str) -> (Odd, u32) {
            self.shows(Some(shown)).odd.unwrap()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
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
        bench.receipts = Receipts::open(&bench.store).unwrap();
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
        assert_eq!(bench.shows(None), Checked::default(), "an older meh");
        let first = bench.right("");
        let has = bench.right(&first);
        assert_eq!(bench.shows(None).odd, Some((Odd::TooOldToSay, 1)));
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
        let next = bench.right(&checked.receipt.unwrap());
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
        bench.receipts = Receipts::open(&bench.store).unwrap();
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

    #[test]
    fn a_removed_device_leaves_nothing() {
        let mut bench = Bench::new();
        bench.right("");
        bench.receipts.forget(&bench.store, bench.device).unwrap();
        let again = Receipts::open(&bench.store).unwrap();
        assert!(again.held.is_empty());
    }
}
