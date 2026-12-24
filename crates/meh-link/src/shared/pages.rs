use super::State;
use crate::api::views::Inside;
use meh_proto::extension::ExtensionId;
use std::collections::BTreeMap;

impl State {
    pub fn has_use_for_a_page(&self, id: ExtensionId, inside: Inside) -> bool {
        match inside {
            Inside::Account => self.is_signed_in(id),
            Inside::Project => self.real_projects().next().is_some(),
            Inside::Thread | Inside::Settings => false,
        }
    }

    pub(super) fn settle_pages(&mut self) {
        if self.pages_pinned.is_empty() {
            let first = self.first_page();
            self.pages_pinned.extend(first.map(|id| (id, true)));
        }
    }

    fn first_page(&self) -> Option<ExtensionId> {
        let all = self.views(&BTreeMap::new()).into_iter();
        let all = all.filter_map(|its| {
            let id = its.extension.parse().ok()?;
            self.has_use_for_a_page(id, its.inside).then_some(id)
        });
        all.min_by_key(|id| {
            let since = self.installed_since(id.as_str());
            (since.map(|(_, on_since_ms)| on_since_ms), *id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{extensions::PinPage, settings::Change},
        shared::{Project, SignedIn, setting::CantSet},
    };
    use meh_proto::{
        extension::{Kept, Package},
        id::ProjectId,
    };
    use serde_json::json;

    fn id(id: &str) -> ExtensionId {
        id.parse().unwrap()
    }

    fn adds(state: &mut State, name: &str, of: &str, on_since_ms: u64) {
        let page = json!({"name": name, "icon": "box", "of": of});
        let account = json!({
            "authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "toy", "scopes": [], "hosts": {"acme.dev": "Bearer"},
        });
        let mut ours = json!({"api": 11, "page": page});
        if of == "account" {
            ours["account"] = account;
        }
        let manifest = json!({"name": name, "extensions": {"tools.meh": ours}}).to_string();
        let mut kept = Kept::without_files(&Package::new(manifest, ""));
        kept.on_since_ms = on_since_ms;
        state.extensions.insert(name.to_owned(), kept);
    }

    fn signs_in(state: &mut State, name: &str) {
        state.accounts.insert(id(name), SignedIn::default());
    }

    fn pins(state: &State) -> Vec<(&str, bool)> {
        let all = state.pages_pinned.iter();
        all.map(|(id, pinned)| (id.as_str(), *pinned)).collect()
    }

    fn pin(state: &mut State, name: &str, pinned: bool) -> Result<(), CantSet> {
        let extension = id(name);
        state.show(&PinPage { extension, pinned }, 1)?;
        state.settle(1);
        Ok(())
    }

    #[test]
    fn the_first_page_is_pinned_once_its_of_use_and_stays_whatever_comes() {
        let mut state = State::default();
        adds(&mut state, "errors", "account", 0);
        adds(&mut state, "graph", "project", 5);
        adds(&mut state, "board", "project", 6);
        state.settle(1);
        assert_eq!(pins(&state), [], "no project, and nobody signed in");

        state
            .projects
            .insert(ProjectId::made_at(1), Project::default());
        state.settle(1);
        assert_eq!(pins(&state), [("graph", true)], "the one that came first");

        signs_in(&mut state, "errors");
        state.settle(1);
        assert_eq!(pins(&state), [("graph", true)]);
        state.accounts.clear();
        state.settle(1);
        assert_eq!(pins(&state), [("graph", true)]);
    }

    #[test]
    fn a_pin_survives_signing_out_and_what_you_unpinned_stays_that_way() {
        let mut state = State::default();
        adds(&mut state, "errors", "account", 0);
        adds(&mut state, "costs", "account", 1);
        signs_in(&mut state, "errors");
        state.settle(1);
        signs_in(&mut state, "costs");
        state.accounts.remove(&id("errors"));
        state.settle(1);
        assert_eq!(pins(&state), [("errors", true)]);

        pin(&mut state, "errors", false).unwrap();
        assert_eq!(pins(&state), [("errors", false)], "costs isn't pinned");
    }

    fn turn(state: &mut State, name: &str, on: bool) {
        let extension = name.to_owned();
        let turned = Change::TurnExtension { extension, on };
        state.show(&turned, 2).unwrap();
        state.settle(2);
    }

    #[test]
    fn what_you_chose_is_still_so_when_an_extension_comes_back() {
        let mut state = State::default();
        let project = ProjectId::made_at(1);
        state.projects.insert(project, Project::default());
        adds(&mut state, "graph", "project", 0);
        state.settle(1);
        pin(&mut state, "graph", false).unwrap();
        turn(&mut state, "graph", false);
        assert!(pin(&mut state, "graph", true).is_err(), "it's off");
        pin(&mut state, "graph", false).unwrap();
        turn(&mut state, "graph", true);
        assert_eq!(pins(&state), [("graph", false)]);

        adds(&mut state, "board", "project", 1);
        state.settle(1);
        turn(&mut state, "graph", false);
        assert_eq!(pins(&state), [("graph", false)], "board isn't the first");
    }
}
