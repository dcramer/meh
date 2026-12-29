use crate::local::{LocalStore, collections};
use meh_link::icons::sum_of;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub type Pictures = BTreeMap<String, Arc<[u8]>>;

pub(crate) struct ImageCache {
    kept: LocalStore,
    here: BTreeMap<String, (String, Arc<[u8]>)>,
    coming: BTreeSet<String>,
    is_untold: bool,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Follows {
    pub changed: bool,
    pub asks: Vec<String>,
}

impl ImageCache {
    pub(crate) fn on(kept: LocalStore) -> Self {
        Self {
            kept,
            here: BTreeMap::new(),
            coming: BTreeSet::new(),
            is_untold: false,
        }
    }

    pub(crate) fn follow(&mut self, listed: &BTreeMap<String, String>) -> Follows {
        let before = self.here.len();
        self.here.retain(|name, _| listed.contains_key(name));
        let mut follows = Follows {
            changed: self.here.len() != before,
            asks: vec![],
        };
        for (name, sum) in listed {
            if self.here.get(name).is_some_and(|(its, _)| its == sum) {
                continue;
            }
            let kept = self.kept.items::<collections::Drawings>().get(sum);
            match kept.filter(|png| sum_of(png) == *sum) {
                Some(png) => {
                    let its = (sum.clone(), png.into());
                    self.here.insert(name.clone(), its);
                    follows.changed = true;
                }
                None if self.coming.insert(sum.clone()) => follows.asks.push(sum.clone()),
                None => {}
            }
        }
        follows
    }

    pub(crate) fn came(
        &mut self,
        listed: &BTreeMap<String, String>,
        sum: &str,
        png: Option<Vec<u8>>,
    ) -> Option<Pictures> {
        if !self.coming.remove(sum) {
            return None;
        }
        if let Some(png) = png {
            let shared: Arc<[u8]> = png.as_slice().into();
            self.kept
                .items::<collections::Drawings>()
                .put(&sum.to_owned(), png);
            for (name, _) in listed.iter().filter(|(_, its)| *its == sum) {
                let its = (sum.to_owned(), shared.clone());
                self.here.insert(name.clone(), its);
                self.is_untold = true;
            }
        }
        let is_told = self.coming.is_empty() && std::mem::take(&mut self.is_untold);
        is_told.then(|| self.all())
    }

    pub(crate) fn all(&self) -> Pictures {
        let here = self.here.iter();
        here.map(|(name, (_, png))| (name.clone(), png.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(all: &[(&str, &[u8])]) -> BTreeMap<String, String> {
        let all = all.iter();
        all.map(|(name, png)| ((*name).to_owned(), sum_of(png)))
            .collect()
    }

    #[test]
    fn a_drawing_is_asked_for_once_and_the_old_one_stays_until_the_new_one_is_here() {
        let kept = LocalStore::memory();
        let mut drawings = ImageCache::on(kept.clone());
        let first = listed(&[("acme", b"one")]);
        let sum = sum_of(b"one");
        assert_eq!(drawings.follow(&first).asks, std::slice::from_ref(&sum));
        assert_eq!(drawings.follow(&first), Follows::default());
        assert_eq!(drawings.came(&first, &sum, None), None);
        assert_eq!(drawings.follow(&first).asks, std::slice::from_ref(&sum));
        assert!(drawings.came(&first, &sum, Some(b"one".to_vec())).is_some());

        let second = listed(&[("acme", b"two")]);
        let follows = drawings.follow(&second);
        assert_eq!(
            (follows.changed, follows.asks),
            (false, vec![sum_of(b"two")])
        );
        assert_eq!(*drawings.all()["acme"], *b"one");
        assert!(
            drawings
                .came(&second, &sum_of(b"two"), Some(b"two".to_vec()))
                .is_some()
        );
        assert_eq!(*drawings.all()["acme"], *b"two");

        let mut again = ImageCache::on(kept.clone());
        let from_disk = Follows {
            changed: true,
            asks: vec![],
        };
        assert_eq!(again.follow(&second), from_disk);
        assert_eq!(again.all(), drawings.all());
        assert!(again.follow(&BTreeMap::new()).changed);

        let sum = sum_of(b"late");
        let mut elsewhere = ImageCache::on(LocalStore::memory());
        let late = elsewhere.came(&BTreeMap::new(), &sum, Some(b"late".to_vec()));
        assert_eq!(late, None);
        let kept = elsewhere.kept.items::<collections::Drawings>();
        assert_eq!(kept.get(&sum), None, "another gateway was asked for it");
        assert!(again.all().is_empty());
    }

    #[test]
    fn those_that_come_together_are_told_once_also_if_the_last_one_fails() {
        let mut drawings = ImageCache::on(LocalStore::memory());
        let both = listed(&[("acme", b"one"), ("other", b"two")]);
        assert_eq!(drawings.follow(&both).asks.len(), 2);
        assert_eq!(
            drawings.came(&both, &sum_of(b"one"), Some(b"one".to_vec())),
            None
        );
        let told = drawings.came(&both, &sum_of(b"two"), None).unwrap();
        assert!(told.keys().eq(["acme"]));
    }
}
