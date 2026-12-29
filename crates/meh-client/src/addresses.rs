use crate::domain_proxy::{Gate, Gates};
use rand::RngExt as _;
use std::collections::BTreeMap;

pub const LEFT: &str = include_str!("addresses/left.html");
const MOST: usize = 256;

pub struct Addresses<T> {
    gates: Gates,
    made: BTreeMap<u64, Made<T>>,
}

struct Made<T> {
    path: String,
    page: Option<T>,
    gate: Option<Gate>,
}

impl<T> Addresses<T> {
    pub fn new(gates: Gates) -> Self {
        Self {
            gates,
            made: BTreeMap::new(),
        }
    }

    pub fn make(&mut self, frame: u64, page: T) -> String {
        if self.made.len() >= MOST {
            self.made.pop_first();
        }
        let path = format!("{:032x}", rand::rng().random::<u128>());
        let made = Made {
            path: path.clone(),
            page: Some(page),
            gate: None,
        };
        self.made.insert(frame, made);
        path
    }

    fn at(&mut self, path: &str) -> Option<&mut Made<T>> {
        let path = path.strip_prefix('/')?;
        self.made.values_mut().find(|made| made.path == path)
    }

    pub fn take(&mut self, path: &str) -> Option<T> {
        self.at(path)?.page.take()
    }

    pub fn reaches(&mut self, path: &str, domains: Vec<String>) {
        let gates = self.gates.clone();
        if let Some(made) = self.at(path) {
            made.gate = (!domains.is_empty()).then(|| gates.open(domains));
        }
    }

    pub fn leave(&mut self, frame: u64) {
        self.made.remove(&frame);
    }

    pub fn clear(&mut self) {
        self.made.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_to_its_page_once_and_never_after_its_frame_is_gone() {
        let mut addresses = Addresses::new(Gates::default());
        let [first, second, gone] = [1, 2, 3].map(|frame| addresses.make(frame, frame * 10));
        assert!(first.len() == 32 && first != second);
        addresses.leave(3);
        for (path, page) in [
            (format!("/{second}"), Some(20)),
            (format!("/{second}"), None),
            (format!("/{gone}"), None),
            (format!("/{first}/"), None),
            (first.clone(), None),
            ("/".into(), None),
            (format!("/{first}"), Some(10)),
        ] {
            assert_eq!(addresses.take(&path), page, "{path}");
        }
        let last = addresses.make(4, 40);
        addresses.clear();
        assert_eq!(addresses.take(&format!("/{last}")), None);
    }

    #[test]
    fn only_so_many_are_kept() {
        let mut addresses = Addresses::new(Gates::default());
        let made: Vec<_> = (0..=MOST as u64).map(|at| addresses.make(at, at)).collect();
        assert_eq!(addresses.take(&format!("/{}", made[0])), None);
        assert!(addresses.take(&format!("/{}", made[1])).is_some());
    }
}
