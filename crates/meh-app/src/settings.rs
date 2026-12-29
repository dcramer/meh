mod advanced;
mod connectors;
mod credits;
mod devices;
mod extensions;
pub use devices::is_slow;
pub use extensions::Take;
pub use profiles::Unfolded;
mod general;
pub mod habitat;
mod licenses;
pub mod meters;
mod page;
mod profiles;
mod virtual_list;

mod breadcrumbs;
mod projects;
mod queries;
mod repository;
mod scope_controls;
mod search;
mod skills;
mod speech;
pub mod themes;
mod usage;
mod vocabulary;
mod warnings;

use crate::{
    activity,
    app_state::AppState,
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
use meh_client::{settings::Wanted, sidebar::Page};
use meh_link::system_load::ResourcePressure;
use meh_proto::id::DeviceId;
use page::page;
use queries::Shown;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectIconBusy {
    Uploading,
    Finding,
}

#[derive(Default)]
pub struct ProjectIconWork {
    pub busy: Option<ProjectIconBusy>,
    pub message: Option<String>,
    pub generation: u64,
}

#[derive(Default)]
pub struct Fields {
    held: BTreeMap<String, Held>,
    pub your_threads: advanced::Unsent,
    pub licenses: Option<Entity<licenses::LicenseList>>,
    pub notifications: Option<AllNotifications>,
    adds_word: vocabulary::Adds,
    pub activity: activity::View,
    pub connectors: connectors::State,
    pub extensions: extensions::Shown,
    pub project_icons: BTreeMap<meh_proto::id::ProjectId, ProjectIconWork>,
    pub its_view: ItsView,
    pub in_view: InputsInView,
    pub asks_load: Option<Task<()>>,
    pub meter: Option<(DeviceId, ResourcePressure)>,
    pub manages: Option<devices::Manages>,
    pub check: Option<devices::Check>,
    pub turned: BTreeSet<String>,
    typing: Option<advanced::Typing>,
    counting: Option<Task<()>>,
    searches: search::Searches,
    pub models: profiles::Unfolded,
    pub unfolded: BTreeSet<&'static str>,
    pub scroll: ScrollHandle,
    shown: Shown,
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
            activity: self.activity,
            connectors: self.connectors.start_over(),
            extensions: self.extensions.start_over(),
            meter: self.meter,
            searches: self.searches,
            ..Self::default()
        }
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

type Save = Rc<dyn Fn(&mut Shell, String, &mut Window, &mut Context<Shell>)>;

impl Shell {
    pub fn arrive_at_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            At::KeyModels(_) => {
                self.fields.searches.remove(profiles::SEARCH);
                self.fields.models = profiles::Unfolded::default();
            }
            At::Device(id) if !self.is_a_client(id, cx) => self.follow_load(id, cx),
            At::ThreadsOn(id) => self.arrive_at_threads_on(id, cx),
            At::Settings(Page::Connectors) | At::FoundConnectors | At::AddConnector(_) => {
                match self.at {
                    At::AddConnector(project) => self.fields.connectors.adds_only_for(project),
                    At::Settings(_) => self.fields.connectors.adds_as_before(),
                    _ => {}
                }
                self.fields.searches.remove(connectors::FOUND);
                self.fields.searches.remove(connectors::ADDING);
                self.hub.update(cx, AppState::look_for_icons);
            }
            At::Project(project) => {
                self.fields.unfolded.clear();
                self.fields.searches.remove(projects::ITS_SKILLS);
                self.fields.searches.remove(projects::ITS_CONNECTORS);
                self.fields.connectors.adds_only_for(project);
                self.hub.update(cx, AppState::look_for_icons);
            }
            At::Settings(Page::Skills) => self.hub.update(cx, AppState::look_for_icons),
            At::Skills(_) => {
                self.fields.searches.remove(skills::SEARCH);
                self.hub.update(cx, AppState::look_for_icons);
            }
            At::ConnectorTools(_) => self.start_searching_tools(window, cx),
            At::Notifications => self.arrive_at_notifications(cx),
            At::Licenses => {
                let shell = cx.weak_entity();
                let list = cx.new(|cx| licenses::LicenseList::new(shell, window, cx));
                self.fields.licenses = Some(list);
            }
            _ => {}
        }
        self.follow_whats_shown(cx);
    }

    pub fn change(&self, wanted: impl Into<Wanted>, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| hub.change(wanted, cx));
    }

    pub fn saved_field(
        &mut self,
        key: &str,
        value: &str,
        placeholder: impl Into<SharedString>,
        save: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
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
        cx.subscribe_in(&field, window, move |shell, field, event, window, cx| {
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
                    save(shell, now, window, cx);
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
        let tabs = self.is_sidebar_hidden(window).then(|| {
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
        if let At::ThreadsOn(id) = at {
            return self.render_threads_on(id, tabs, window, cx);
        }
        let mut content: Vec<_> = tabs.into_iter().collect();
        content.extend(match at {
            At::Settings(Page::General) => self.render_general(cx),
            At::Credits => self.render_credits(window, cx),
            At::Words => self.render_words(window, cx),
            At::Settings(Page::Profiles) => self.render_profiles(window, cx),
            At::Profile(id) => self.render_profile(id, cx),
            At::KeyModels(key) => self.render_models_page(key, window, cx),
            At::Settings(Page::Projects) => self.render_projects(window, cx),
            At::Settings(Page::Connectors) => self.render_connectors(window, cx),
            At::Connector(id) => self.render_connector(id, cx),
            At::ExtensionRepositories => self.render_repositories(cx),
            At::ExtensionSettings(id) => self.render_extension_page(id, window, cx),
            At::FoundConnectors => self.render_found_connectors(window, cx),
            At::AddConnector(project) => self.render_add_connector_for(project, window, cx),
            At::Settings(Page::Skills) => self.render_skills(window, cx),
            At::Skills(mark) => self.render_skills_of(mark, window, cx),
            At::Settings(Page::Extensions) => self.render_extensions(window, cx),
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
