use super::{Actor, Done};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::icon_loader::{self, IconFinish, IconLoader};
use serde_json::json;
use std::collections::BTreeMap;

pub(super) type ProjectIcons = IconLoader<Vec<u8>>;

impl Actor {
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
        let wanted = icon_loader::project_and_space_icon_sums(&self.board.index);
        let removed: Vec<String> = self
            .project_icons
            .retain_wanted(&wanted)
            .into_iter()
            .map(|(sum, _)| sum)
            .collect();

        let mut added = BTreeMap::new();
        for sum in &wanted {
            if self.project_icons.contains(sum) {
                continue;
            }
            if let Some(png) = self.copies.cached_icon(sum)
                && self.project_icons.insert_loaded(sum.clone(), png.clone())
            {
                added.insert(sum.clone(), png);
            }
        }
        self.tell_project_icons_delta(&added, &removed);

        let Some(link) = self.board.link.clone() else {
            return;
        };
        let (generation, to_fetch) = self.project_icons.start_fetches(wanted);
        for sum in to_fetch {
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
        let result = self.project_icons.finish(generation, &sum, png, || {
            icon_loader::is_wanted_icon(&self.board.index, &sum, false)
        });
        if matches!(result, IconFinish::Stored)
            && let Some(png) = self.project_icons.get(&sum)
        {
            let added = BTreeMap::from([(sum, png.clone())]);
            self.tell_project_icons_delta(&added, &[]);
        }
    }
}
