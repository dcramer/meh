use crate::extension::may_be_an_agents;
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

const MOST: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CustomHarness(&'static str);

static NAMES: Mutex<BTreeMap<&'static str, &'static str>> = Mutex::new(BTreeMap::new());

fn names() -> MutexGuard<'static, BTreeMap<&'static str, &'static str>> {
    NAMES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn for_good(text: &str) -> &'static str {
    Box::leak(Box::from(text))
}

impl CustomHarness {
    pub(super) fn of(id: &str) -> Option<Self> {
        let mut names = names();
        if let Some((id, _)) = names.get_key_value(id) {
            return Some(Self(id));
        }
        if !may_be_an_agents(id) || names.len() >= MOST {
            return None;
        }
        let id = for_good(id);
        names.insert(id, id);
        Some(Self(id))
    }

    pub(super) fn is_called(self, name: &str) {
        let mut names = names();
        let known = names.get(self.0);
        if !name.is_empty() && known.is_some_and(|known| *known != name) {
            let name = for_good(name);
            names.insert(self.0, name);
        }
    }

    pub(super) fn id(self) -> &'static str {
        self.0
    }

    pub(super) fn name(self) -> &'static str {
        names().get(self.0).copied().unwrap_or(self.0)
    }
}
