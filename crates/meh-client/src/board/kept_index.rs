use crate::cache::{Cache, Shelf, pack, unpack};
use meh_link::api::Index;

const NAME: &str = "index";
pub(crate) const KEPT_BYTES: u64 = 8 << 20;

pub struct KeptIndex(Shelf);

impl KeptIndex {
    pub fn on(cache: &Cache) -> Self {
        Self(cache.shelf(NAME, KEPT_BYTES))
    }

    pub(super) fn get(&self) -> Option<(u64, Index)> {
        self.0.get(NAME).and_then(|kept| unpack(&kept))
    }

    pub(super) fn put(&self, heard_ms: u64, index: &Index) {
        let mut index = index.clone();
        index.threads.retain(|_, listed| listed.summary.seq > 0);
        if let Some(packed) = pack(&(heard_ms, index)) {
            self.0.put(NAME, packed);
        }
    }
}
