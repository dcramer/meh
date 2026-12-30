use meh_link::{api::Index, icons::Icon};
use std::collections::{BTreeMap, BTreeSet};

fn project_and_space_icon_refs(index: &Index) -> impl Iterator<Item = &Icon> {
    let projects = index
        .state
        .projects
        .values()
        .filter_map(|project| project.icon.as_ref()?.image.as_ref());
    let spaces = index
        .spaces
        .iter()
        .filter(|(id, _)| crate::spaces::is_shown(index, (**id).into()))
        .filter_map(|(_, space)| space.icon.as_ref()?.base.image.as_ref());
    projects.chain(spaces)
}

pub fn project_and_space_icon_sums(index: &Index) -> BTreeSet<String> {
    project_and_space_icon_refs(index)
        .map(|icon| icon.sum.clone())
        .collect()
}

pub fn project_and_space_icons(index: &Index) -> BTreeMap<String, Icon> {
    project_and_space_icon_refs(index)
        .map(|icon| (icon.sum.clone(), icon.clone()))
        .collect()
}

pub fn all_icons(index: &Index) -> BTreeMap<String, Icon> {
    let mut wanted = project_and_space_icons(index);
    for icon in index.icons.values() {
        wanted
            .entry(icon.sum.clone())
            .or_insert_with(|| icon.clone());
    }
    wanted
}

pub fn is_wanted_icon(index: &Index, sum: &str, include_site_icons: bool) -> bool {
    if project_and_space_icon_refs(index).any(|icon| icon.sum == sum) {
        return true;
    }
    include_site_icons && index.icons.values().any(|icon| icon.sum == sum)
}

#[derive(Debug, PartialEq, Eq)]
pub struct IconSync<T> {
    pub generation: u64,
    pub evicted: Vec<(String, T)>,
    pub fetch: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IconFinish<T> {
    Stored,
    Discarded(T),
    Failed,
}

#[derive(Debug)]
pub struct IconLoader<T> {
    loaded: BTreeMap<String, T>,
    in_flight: BTreeSet<String>,
    generation: u64,
    rev: u64,
}

impl<T> Default for IconLoader<T> {
    fn default() -> Self {
        Self {
            loaded: BTreeMap::new(),
            in_flight: BTreeSet::new(),
            generation: 0,
            rev: 0,
        }
    }
}

impl<T> IconLoader<T> {
    pub fn get(&self, sum: &str) -> Option<&T> {
        self.loaded.get(sum)
    }

    pub fn contains(&self, sum: &str) -> bool {
        self.loaded.contains_key(sum)
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn retain_wanted(&mut self, wanted: &BTreeSet<String>) -> Vec<(String, T)> {
        let gone: Vec<String> = self
            .loaded
            .keys()
            .filter(|sum| !wanted.contains(*sum))
            .cloned()
            .collect();
        let mut evicted = Vec::with_capacity(gone.len());
        for sum in gone {
            if let Some(value) = self.loaded.remove(&sum) {
                evicted.push((sum, value));
            }
        }
        if !evicted.is_empty() {
            self.rev = self.rev.wrapping_add(1);
        }
        self.in_flight.retain(|sum| wanted.contains(sum));
        evicted
    }

    pub fn insert_loaded(&mut self, sum: String, value: T) -> bool {
        if self.loaded.contains_key(&sum) {
            return false;
        }
        self.in_flight.remove(&sum);
        self.loaded.insert(sum, value);
        self.rev = self.rev.wrapping_add(1);
        true
    }

    pub fn start_fetches(
        &mut self,
        wanted: impl IntoIterator<Item = String>,
    ) -> (u64, Vec<String>) {
        let generation = self.generation;
        let mut fetch = Vec::new();
        for sum in wanted {
            if !self.loaded.contains_key(&sum) && self.in_flight.insert(sum.clone()) {
                fetch.push(sum);
            }
        }
        (generation, fetch)
    }

    pub fn sync(&mut self, wanted: &BTreeSet<String>) -> IconSync<T> {
        let evicted = self.retain_wanted(wanted);
        let (generation, fetch) = self.start_fetches(wanted.iter().cloned());
        IconSync {
            generation,
            evicted,
            fetch,
        }
    }

    pub fn finish(
        &mut self,
        generation: u64,
        sum: &str,
        value: Option<T>,
        is_wanted: impl FnOnce() -> bool,
    ) -> IconFinish<T> {
        if self.generation != generation {
            return match value {
                Some(value) => IconFinish::Discarded(value),
                None => IconFinish::Failed,
            };
        }
        self.in_flight.remove(sum);
        let Some(value) = value else {
            return IconFinish::Failed;
        };
        if self.loaded.contains_key(sum) || !is_wanted() {
            return IconFinish::Discarded(value);
        }
        self.loaded.insert(sum.to_owned(), value);
        self.rev = self.rev.wrapping_add(1);
        IconFinish::Stored
    }

    pub fn reset_in_flight(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.in_flight.clear();
    }

    pub fn clear(&mut self) -> Vec<(String, T)> {
        let had_any = !self.loaded.is_empty();
        let evicted: Vec<_> = std::mem::take(&mut self.loaded).into_iter().collect();
        if had_any {
            self.rev = self.rev.wrapping_add(1);
        }
        self.reset_in_flight();
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{SpaceSummary, spaces::SpaceIconOverride},
        shared::{Project, ProjectIconOverride},
    };
    use meh_proto::id::{DeviceId, ProjectId, SpaceId, ThreadId};

    fn sums(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn icon(sum: &str) -> Icon {
        Icon {
            sum: sum.to_owned(),
            fades_on_dark: false,
            fades_on_light: false,
        }
    }

    #[test]
    fn deduplicates_in_flight_and_ignores_stale_generation_replies() {
        let mut loader = IconLoader::<&str>::default();
        let first = loader.sync(&sums(&["a", "b"]));
        assert_eq!(first.generation, 0);
        assert!(first.evicted.is_empty());
        assert_eq!(first.fetch, vec!["a", "b"]);

        let again = loader.sync(&sums(&["a", "b"]));
        assert!(
            again.fetch.is_empty(),
            "in-flight sums must be deduplicated"
        );

        loader.reset_in_flight();
        assert_eq!(loader.generation(), 1);
        let after_reset = loader.sync(&sums(&["a"]));
        assert_eq!(after_reset.generation, 1);
        assert_eq!(after_reset.fetch, vec!["a"]);

        assert_eq!(
            loader.finish(0, "a", Some("old-a"), || {
                panic!("is_wanted must not run for stale generation")
            }),
            IconFinish::Discarded("old-a")
        );
        assert_eq!(loader.get("a"), None);
        assert_eq!(loader.rev(), 0);
        assert!(
            loader.sync(&sums(&["a"])).fetch.is_empty(),
            "stale reply must not clear active generation's in-flight tracking"
        );

        assert_eq!(
            loader.finish(1, "a", Some("new-a"), || true),
            IconFinish::Stored
        );
        assert_eq!(loader.get("a"), Some(&"new-a"));
        assert_eq!(loader.rev(), 1);
    }

    #[test]
    fn evicts_unwanted_sums_and_discards_no_longer_wanted_or_duplicate_completions() {
        let mut loader = IconLoader::<&str>::default();
        let gen0 = loader.sync(&sums(&["a", "b"])).generation;
        assert_eq!(
            loader.finish(gen0, "a", Some("img-a"), || true),
            IconFinish::Stored
        );
        assert_eq!(loader.rev(), 1);

        let sync = loader.sync(&sums(&["c"]));
        assert_eq!(sync.evicted, vec![("a".to_owned(), "img-a")]);
        assert_eq!(sync.fetch, vec!["c"]);
        assert_eq!(loader.rev(), 2);

        assert_eq!(
            loader.finish(gen0, "b", Some("img-b"), || false),
            IconFinish::Discarded("img-b")
        );
        assert_eq!(loader.get("b"), None);

        assert_eq!(
            loader.finish(gen0, "c", None, || {
                panic!("is_wanted must not run on failed fetch")
            }),
            IconFinish::Failed
        );
        assert_eq!(loader.sync(&sums(&["c"])).fetch, vec!["c"]);

        assert!(loader.insert_loaded("c".to_owned(), "cached-c"));
        let rev_after_cached = loader.rev();
        assert_eq!(
            loader.finish(gen0, "c", Some("net-c"), || {
                panic!("is_wanted must not run for already-loaded sum")
            }),
            IconFinish::Discarded("net-c")
        );
        assert_eq!(loader.get("c"), Some(&"cached-c"));
        assert_eq!(loader.rev(), rev_after_cached);
    }

    #[test]
    fn clear_evicts_loaded_bumps_rev_and_advances_generation() {
        let mut loader = IconLoader::<&str>::default();
        let gen0 = loader.sync(&sums(&["a", "b"])).generation;
        assert_eq!(
            loader.finish(gen0, "a", Some("img-a"), || true),
            IconFinish::Stored
        );
        let rev_before = loader.rev();

        let drained = loader.clear();
        assert_eq!(drained, vec![("a".to_owned(), "img-a")]);
        assert_eq!(loader.rev(), rev_before + 1);
        assert_eq!(loader.generation(), gen0 + 1);
        assert_eq!(
            loader.finish(gen0, "b", Some("late-b"), || true),
            IconFinish::Discarded("late-b")
        );

        let rev_empty = loader.rev();
        assert!(loader.clear().is_empty());
        assert_eq!(loader.rev(), rev_empty);
        assert_eq!(loader.generation(), gen0 + 2);
    }

    #[test]
    fn collects_project_space_and_site_icons_respecting_space_visibility() {
        let mut index = Index::default();
        let project = Project {
            name: "api".into(),
            icon: Some(ProjectIconOverride {
                image: Some(icon("proj-sum")),
                ..ProjectIconOverride::default()
            }),
            ..Project::default()
        };
        index.state.projects.insert(ProjectId::made_at(1), project);
        index.icons.insert("github.com".into(), icon("site-sum"));

        let space_id = SpaceId::made_at(2);
        index.spaces.insert(
            space_id,
            SpaceSummary {
                thread_id: ThreadId::made_at(3),
                owner_device_id: DeviceId::made_at(4),
                name: "Home".into(),
                group: None,
                icon: Some(SpaceIconOverride::from_image(icon("space-sum"))),
                linked_projects: BTreeSet::new(),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );

        assert_eq!(
            project_and_space_icon_sums(&index),
            sums(&["proj-sum", "space-sum"])
        );
        assert_eq!(
            all_icons(&index).keys().cloned().collect::<Vec<_>>(),
            vec!["proj-sum", "site-sum", "space-sum"]
        );
        assert!(is_wanted_icon(&index, "proj-sum", false));
        assert!(!is_wanted_icon(&index, "site-sum", false));
        assert!(is_wanted_icon(&index, "site-sum", true));
        assert!(is_wanted_icon(&index, "space-sum", false));

        index.spaces.get_mut(&space_id).unwrap().deleting = true;
        assert_eq!(project_and_space_icon_sums(&index), sums(&["proj-sum"]));
        assert_eq!(
            all_icons(&index).keys().cloned().collect::<Vec<_>>(),
            vec!["proj-sum", "site-sum"]
        );
        assert!(!is_wanted_icon(&index, "space-sum", true));
    }
}
