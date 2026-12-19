use super::Op;
use crate::now_ms;
use meh_link::{
    keys::{DeviceKey, PublicKey, Purpose},
    pairing::Bytes,
    shared::Refused,
};
use meh_proto::{hlc::Stamp, id::DeviceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub stamp: Stamp,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub change: String,
    pub signature: Bytes,
}

impl Signed {
    pub fn new(change: &Change, key: &DeviceKey) -> Self {
        let change = serde_json::to_string(change).expect("changes always serialize");
        let signature = Bytes(key.sign(Purpose::Change, change.as_bytes()));
        Self { change, signature }
    }

    pub fn all(
        ops: impl IntoIterator<Item = Op>,
        mut newest: Option<Stamp>,
        device: DeviceId,
        key: &DeviceKey,
    ) -> Vec<Self> {
        let sign = |op| {
            let stamp = after(newest, device, now_ms());
            newest = Some(stamp);
            Self::new(&Change { stamp, op }, key)
        };
        ops.into_iter().map(sign).collect()
    }

    pub(super) fn read(&self) -> Result<Change, Refused> {
        serde_json::from_str(&self.change).map_err(|_| Refused::Unreadable)
    }

    pub(super) fn is_by(&self, key: PublicKey) -> Result<(), Refused> {
        let its = key.verify(Purpose::Change, self.change.as_bytes(), &self.signature.0);
        its.map_err(|_| Refused::BadSignature)
    }
}

pub fn after(newest: Option<Stamp>, device: DeviceId, now_ms: u64) -> Stamp {
    let last = newest.filter(|last| last.ms >= now_ms);
    let (ms, count) = last.map_or((now_ms, 0), |last| (last.ms, last.count + 1));
    Stamp { ms, count, device }
}
