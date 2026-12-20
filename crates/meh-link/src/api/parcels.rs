use meh_proto::id::{ParcelId, ThreadId};
use serde::{Deserialize, Serialize};

pub const MOST_BYTES: u64 = 256 * 1024 * 1024;
pub const PART: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parcel {
    pub id: ParcelId,
    pub from: ThreadId,
    pub files: Vec<Enclosed>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enclosed {
    pub name: String,
    pub size: u64,
    pub sum: String,
}

impl Parcel {
    pub fn size(&self) -> u64 {
        let sizes = self.files.iter().map(|file| file.size);
        sizes.fold(0, u64::saturating_add)
    }
}
