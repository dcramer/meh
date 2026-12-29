use super::{Actor, Done};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct ProjectIcons {
    loaded: BTreeMap<String, Vec<u8>>,
    in_flight: BTreeSet<String>,
    generation: u64,
}

impl ProjectIcons {
    pub(super) fn clear(&mut self) {
        self.loaded.clear();
        self.in_flight.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn reset_in_flight(&mut self) {
        self.in_flight.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

impl Actor {
    fn wanted_project_icon_sums(&self) -> BTreeSet<String> {
        let index = &self.board.index;
        let projects = index.state.projects.values();
        let projects = projects.filter_map(|project| project.icon.as_ref());
        let spaces = index.spaces.iter();
        let spaces = spaces.filter(|(id, _)| meh_client::spaces::is_shown(index, (**id).into()));
        let spaces = spaces.filter_map(|(_, space)| Some(&space.icon.as_ref()?.base));
        let images = projects
            .chain(spaces)
            .filter_map(|icon| icon.image.as_ref());
        images.map(|image| image.sum.clone()).collect()
    }

    fn tell_project_icons_delta(&self, added: &BTreeMap<String, Vec<u8>>, removed: &[String]) {
        if added.is_empty() && removed.is_empty() {
            return;
        }
        let added: BTreeMap<_, _> = added
            .iter()
            .map(|(sum, png)| (sum.as_str(), STANDARD.encode(png)))
            .collect();
        self.tell(json!({
            "heard": "project_icons",
            "added": added,
            "removed": removed,
        }));
    }

    pub(super) fn bring_project_icons(&mut self) {
        let wanted = self.wanted_project_icon_sums();
        let removed: Vec<String> = self
            .project_icons
            .loaded
            .keys()
            .filter(|sum| !wanted.contains(*sum))
            .cloned()
            .collect();
        for sum in &removed {
            self.project_icons.loaded.remove(sum);
        }
        self.project_icons
            .in_flight
            .retain(|sum| wanted.contains(sum));

        let mut added = BTreeMap::new();
        for sum in &wanted {
            if self.project_icons.loaded.contains_key(sum) {
                continue;
            }
            if let Some(png) = self.copies.cached_icon(sum) {
                self.project_icons.loaded.insert(sum.clone(), png.clone());
                added.insert(sum.clone(), png);
            }
        }
        self.tell_project_icons_delta(&added, &removed);

        let Some(link) = self.board.link.clone() else {
            return;
        };
        let generation = self.project_icons.generation;
        for sum in wanted {
            if self.project_icons.loaded.contains_key(&sum)
                || !self.project_icons.in_flight.insert(sum.clone())
            {
                continue;
            }
            let asked = self.copies.icon(&link, sum.clone());
            let done = self.done.clone();
            self.runtime.spawn(async move {
                let png = asked.await.ok();
                let _ = done.send(Done::ProjectIcon(generation, sum, png));
            });
        }
    }

    pub(super) fn finished_project_icon(
        &mut self,
        generation: u64,
        sum: String,
        png: Option<Vec<u8>>,
    ) {
        if self.project_icons.generation != generation {
            return;
        }
        self.project_icons.in_flight.remove(&sum);
        let wanted = self.wanted_project_icon_sums();
        if let Some(png) = png
            && !self.project_icons.loaded.contains_key(&sum)
            && wanted.contains(&sum)
        {
            let added = BTreeMap::from([(sum.clone(), png.clone())]);
            self.project_icons.loaded.insert(sum, png);
            self.tell_project_icons_delta(&added, &[]);
        }
    }
}
