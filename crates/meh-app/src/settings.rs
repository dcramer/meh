mod about;
mod advanced;
mod connectors;
mod devices;
mod extensions;
pub use extensions::Take;
pub use profiles::Unfolded;
mod general;
pub mod habitat;
mod licenses;
mod long_list;
pub mod meters;
mod page;
mod profiles;

mod projects;
mod search;
mod size_row;
mod skills;
mod speech;
pub mod themes;
mod trail;
mod usage;
mod used_in;

use crate::{
    hub::Hub,
    notifications::AllNotifications,
    panel::{InputsInView, ItsView},
    rows::{Standing, needs_you},
    shell::{At, Shell},
    ui,
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{connectors::row_of, settings::Wanted, sidebar::Page};
use meh_link::{load::Short, shared::Whose};
use meh_proto::{
    id::{DeviceId, KeyId},
    profile::Harness,
};
use page::page;
use size_row::Saves;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Default)]
pub struct Fields {
    held: BTreeMap<String, Held>,
    pub diagnostics: general::UnsharedDiagnostics,
    pub your_threads: general::Unsent,
    pub licenses: Option<Entity<licenses::LicenseList>>,
    pub notifications: Option<AllNotifications>,
    pub connectors: connectors::State,
    pub extensions: extensions::State,
    pub its_view: ItsView,
    pub in_view: InputsInView,
    pub is_getting_a_report: bool,
    pub asks_load: Option<Task<()>>,
    pub meter: Option<(DeviceId, Short)>,
    pub check: Option<devices::Check>,
    pub asked_agent: Option<Harness>,
    pub asked_agents: bool,
    pub checking_skills: BTreeSet<Option<String>>,
    pub turned: BTreeSet<String>,
    refused_sizes: BTreeMap<&'static str, (String, String)>,
    searches: search::Searches,
    pub models: profiles::Unfolded,
    pub unfolded: BTreeSet<&'static str>,
    pub scroll: ScrollHandle,
}

struct Held {
    field: Entity<InputState>,
    last_saved: Rc<RefCell<String>>,
    last_shared: String,
    just_saved: Rc<Cell<bool>>,
}

impl Fields {
    pub fn start_over(self) -> Self {
        Self {
            connectors: self.connectors.start_over(),
            extensions: self.extensions.start_over(),
            meter: self.meter,
            searches: self.searches,
            checking_skills: self.checking_skills,
            ..Self::default()
        }
    }

    fn shows_whats_shared(&mut self, key: &str, saves: Saves) {
        if let Some(held) = self.held.get_mut(key) {
            held.last_shared.clear();
            held.just_saved.set(saves == Saves::Now);
        }
    }

    fn has_saved(&self, key: &str) {
        if let Some(held) = self.held.get(key) {
            held.just_saved.set(true);
        }
    }

    fn why_refused(&self, key: &str) -> Option<String> {
        let (typed, why) = self.refused_sizes.get(key)?;
        let is_still_there = *self.held.get(key)?.last_saved.borrow() == *typed;
        is_still_there.then(|| why.clone())
    }

    pub fn standing(&self, key: &str, window: &Window, cx: &App) -> Option<Standing> {
        let held = self.held.get(key)?;
        let field = held.field.read(cx);
        let is_typing = field.focus_handle(cx).is_focused(window);
        if is_typing && field.value().trim() != *held.last_saved.borrow() {
            Some(Standing::Unsaved)
        } else {
            held.just_saved.get().then_some(Standing::Saved)
        }
    }
}

type Save = Rc<dyn Fn(&mut Shell, String, &mut Context<Shell>)>;

impl Shell {
    pub fn arrive_at_models(&mut self, key: KeyId, cx: &mut Context<Self>) {
        self.fields.searches.remove(profiles::SEARCH);
        self.fields.models = profiles::Unfolded::default();
        self.hub.update(cx, |hub, _| hub.board.looks_at_key(key));
    }

    fn keys_shown(&self, cx: &App) -> Vec<KeyId> {
        let state = &self.hub.read(cx).index.state;
        let shown: Vec<_> = match self.at {
            At::Settings(Page::Profiles) => state.once_for_each_key().collect(),
            At::Profile(id) => state.profiles.get_key_value(&id).into_iter().collect(),
            _ => vec![],
        };
        let shown = shown.into_iter();
        let shown = shown.filter_map(|(_, its)| its.account.provider_key());
        shown.chain(self.key_being_added(cx)).collect()
    }

    pub fn arrive_at_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            At::Settings(Page::Profiles) => {
                self.hub.update(cx, |hub, _| hub.board.looks_at_usage());
            }
            At::Profile(id) => {
                let state = &self.hub.read(cx).index.state;
                let its = state.profiles.get(&id);
                let key = its.and_then(|its| its.account.provider_key());
                self.hub.update(cx, |hub, _| {
                    hub.board.looks_at_usage();
                    key.into_iter().for_each(|key| hub.board.looks_at_key(key));
                });
            }
            At::KeyModels(key) => self.arrive_at_models(key, cx),
            At::Device(id) => self.follow_load(id, cx),
            At::Settings(Page::Connectors) | At::FoundConnectors | At::AddConnector(_) => {
                match self.at {
                    At::AddConnector(project) => self.fields.connectors.adds_only_for(project),
                    At::Settings(_) => self.fields.connectors.adds_as_before(),
                    _ => {}
                }
                self.fields.searches.remove(connectors::FOUND);
                self.fields.searches.remove(connectors::ADDING);
                self.hub.update(cx, Hub::look_for_icons);
                let is_for = &self.fields.connectors.adds_to;
                self.hub
                    .update(cx, |hub, _| hub.board.looks_for_offers(is_for));
            }
            At::Project(project) => {
                self.fields.unfolded.clear();
                self.fields.searches.remove(projects::ITS_SKILLS);
                self.fields.searches.remove(projects::ITS_CONNECTORS);
                self.fields.connectors.adds_only_for(project);
                self.hub.update(cx, |hub, cx| {
                    hub.look_for_icons(cx);
                    hub.board.looks_at_project(project);
                });
            }
            At::Skills(_) => drop(self.fields.searches.remove(skills::SEARCH)),
            At::Connector(_) => drop(self.fields.searches.remove(connectors::SKILLS)),
            At::ConnectorTools(_) => self.start_searching_tools(window, cx),
            At::Notifications => self.arrive_at_notifications(cx),
            At::Licenses => {
                let shell = cx.weak_entity();
                let list = cx.new(|cx| licenses::LicenseList::new(shell, window, cx));
                self.fields.licenses = Some(list);
            }
            At::Settings(Page::Extensions) | At::ExtensionSettings(_) => {
                self.fields.searches.remove(connectors::SKILLS);
                self.hub
                    .update(cx, |hub, _| hub.board.looks_for_extensions());
            }
            _ => {}
        }
        self.follow_whats_shown(cx);
    }

    pub fn follow_whats_shown(&mut self, cx: &mut Context<Self>) {
        let (at, is_for) = (self.at, &self.fields.connectors.adds_to);
        let has_a_service = |id: &Whose| row_of(&self.hub.read(cx).index, *id).is_some();
        let whose = at.whose().filter(has_a_service);
        let is_at_projects_first = self.is_at_projects_first();
        let keys = self.keys_shown(cx);
        let extensions_of_ms = self.hub.update(cx, |hub, _| {
            let board = &mut hub.board;
            match at {
                At::Settings(Page::Profiles) | At::Profile(_) => board.wants_usage(),
                At::KeyModels(key) => board.wants_key(key),
                At::Device(id) => board.wants_load(id),
                At::Project(project) => board.wants_project(project),
                _ => {}
            }
            keys.into_iter().for_each(|key| board.wants_key(key));
            let is_in_settings = matches!(at, At::Settings(_));
            if at.offers_connectors() || is_in_settings && board.offers(is_for).answer.is_none() {
                board.wants_offers(is_for);
            }
            let has_extensions = board.offered_extensions().answer.is_some();
            let lists_extensions = at.page() == Some(Page::Extensions);
            if lists_extensions || (is_in_settings || is_at_projects_first) && !has_extensions {
                board.wants_offered_extensions();
            }
            if let Some(id) = whose {
                board.wants_connector(id);
            }
            board.offered_extensions().at_ms
        });
        self.fields.extensions.follow(extensions_of_ms);
        if let Some(id) = whose {
            self.follow_tools(id, cx);
        }
        self.follow_notifications(cx);
    }

    pub fn change(&self, wanted: impl Into<Wanted>, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| hub.change(wanted, cx));
    }

    pub fn saved_field(
        &mut self,
        key: &str,
        value: &str,
        placeholder: impl Into<SharedString>,
        save: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ui::Field {
        if let Some(held) = self.fields.held.get_mut(key) {
            if held.last_shared != value {
                held.last_shared = value.to_owned();
                let mut last_saved = held.last_saved.borrow_mut();
                if held.field.read(cx).value().trim() == *last_saved && *last_saved != value {
                    value.clone_into(&mut last_saved);
                    let value = value.to_owned();
                    held.field
                        .update(cx, |field, cx| field.set_value(value, window, cx));
                }
            }
            return ui::input(&held.field);
        }
        let value = value.to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value.clone())
        });
        let save: Save = Rc::new(save);
        let last_saved = Rc::new(RefCell::new(value.clone()));
        let (last, just_saved) = (last_saved.clone(), Rc::new(Cell::new(false)));
        let is_saved = just_saved.clone();
        cx.subscribe_in(&field, window, move |shell, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let typed = field.read(cx).value();
                is_saved.set(is_saved.get() && typed.trim() == *last.borrow());
                cx.notify();
            }
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let now = field.read(cx).value().trim().to_owned();
                if now != *last.borrow() {
                    last.borrow_mut().clone_from(&now);
                    is_saved.set(true);
                    save(shell, now, cx);
                    cx.notify();
                }
            }
        })
        .detach();
        let input = ui::input(&field);
        self.fields.held.insert(
            key.to_owned(),
            Held {
                field,
                last_saved,
                last_shared: value,
                just_saved,
            },
        );
        input
    }

    pub fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let at = self.at;
        let tabs =
            Page::ALL.map(|page| {
                let waits = self.has_something_waiting(page, cx);
                ui::choice(page.name(), page.name(), at.page() == Some(page), cx)
                    .gap(px(7.))
                    .children(waits.then(|| needs_you(cx)))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.go(At::Settings(page), window, cx)
                    }))
            });
        let tabs = self.kept.sidebar_hidden.then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(2.))
                .ml(px(-10.))
                .children(tabs)
                .into_any_element()
        });
        if let At::ConnectorTools(id) = at {
            return self.render_tools_of(id, tabs, window, cx);
        }
        let mut content: Vec<_> = tabs.into_iter().collect();
        content.extend(match at {
            At::Settings(Page::General) => self.render_general(window, cx),
            At::Credits => self.render_credits(cx),
            At::Settings(Page::Profiles) => self.render_profiles(window, cx),
            At::Profile(id) => self.render_profile(id, cx),
            At::KeyModels(key) => self.render_models_page(key, window, cx),
            At::Settings(Page::Projects) => self.render_projects(window, cx),
            At::Settings(Page::Connectors) => self.render_connectors(window, cx),
            At::Connector(id) => self.render_connector(id, window, cx),
            At::ExtensionSettings(id) => self.render_extension_page(id, window, cx),
            At::FoundConnectors => self.render_found_connectors(window, cx),
            At::AddConnector(project) => self.render_add_connector_for(project, window, cx),
            At::Settings(Page::Skills) => self.render_skills(window, cx),
            At::Skills(id) => self.render_skills_of(id, window, cx),
            At::Settings(Page::Extensions) => self.render_extensions(cx),
            At::Settings(Page::Advanced) => self.render_advanced(window, cx),
            At::Settings(Page::Devices) => self.render_devices(window, cx),
            At::Device(id) => self.render_device(id, cx),
            At::Project(project) => self.render_project(project, window, cx),
            _ => vec![],
        });
        let gap = if at == At::Credits { px(14.) } else { px(32.) };
        page(format!("{at:?}"), gap, content, &self.fields.scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_check_for_skills_goes_on_when_you_leave_the_page() {
        let mut fields = Fields::default();
        let its = Some("acme/skills".to_owned());
        fields.checking_skills.insert(its.clone());
        let fields = fields.start_over();
        assert!(fields.checking_skills.contains(&its));
        assert!(!fields.checking_skills.contains(&None));
    }
}
