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
pub mod page;
mod profiles;
mod virtual_list;

mod breadcrumbs;
mod projects;
mod queries;
mod repositories;
mod scope_controls;
mod search;
mod skills;
mod speech;
pub mod themes;
mod usage;
mod vocabulary;
pub(crate) mod warnings;

use crate::{
    app_state::AppState,
    notifications::AllNotifications,
    panel::{AccountPageNav, InputsInView, ItsView},
    shell::{At, Shell},
    ui::{
        self,
        rows::{Row, needs_you},
    },
    ui_inspector,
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

const FIELD_WIDTH: Pixels = px(300.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Unsaved,
    Saved,
}

#[derive(Default)]
pub struct Fields {
    held: BTreeMap<String, Held>,
    pub your_threads: advanced::Unsent,
    pub licenses: Option<Entity<licenses::LicenseList>>,
    pub notifications: Option<AllNotifications>,
    adds_word: vocabulary::Adds,
    profile_env: profiles::ProfileEnv,
    pub connectors: connectors::State,
    pub extensions: extensions::Shown,
    pub project_icons: BTreeMap<meh_proto::id::ProjectId, ProjectIconWork>,
    pub its_view: ItsView,
    pub account_nav: AccountPageNav,
    pub in_view: InputsInView,
    pub asks_load: Option<Task<()>>,
    pub meter: Option<(DeviceId, ResourcePressure)>,
    pub manages: Option<devices::Manages>,
    pub check: Option<String>,
    pub turned: BTreeSet<String>,
    typing: Option<advanced::Typing>,
    counting: Option<Task<()>>,
    searches: search::Searches,
    pub models: profiles::Unfolded,
    pub unfolded: BTreeSet<&'static str>,
    pub scroll: ScrollHandle,
    shown: Shown,
}

type SaveField = Box<dyn Fn(&mut Shell, String, &mut Window, &mut Context<Shell>)>;

struct Held {
    field: Entity<InputState>,
    save: Rc<RefCell<SaveField>>,
    last_saved: Rc<RefCell<String>>,
    last_shared: String,
    just_saved: Rc<Cell<bool>>,
}

impl Fields {
    pub fn start_over(self) -> Self {
        Self {
            connectors: self.connectors.start_over(),
            extensions: self.extensions.start_over(),
            account_nav: self.account_nav,
            meter: self.meter,
            searches: self.searches,
            project_icons: self
                .project_icons
                .into_iter()
                .filter(|(_, work)| work.busy.is_some())
                .collect(),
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

    #[cfg(test)]
    pub(crate) fn held_field(&self, key: &str) -> Option<Entity<InputState>> {
        self.held.get(key).map(|held| held.field.clone())
    }

    pub fn cancel_focused_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        for held in self.held.values() {
            if held.field.read(cx).focus_handle(cx).is_focused(window) {
                let saved = held.last_saved.borrow().clone();
                if held.field.read(cx).value() != saved {
                    held.field
                        .update(cx, |field, cx| field.set_value(saved, window, cx));
                }
                return true;
            }
        }
        self.adds_word.is_focused(window, cx)
            || self.profile_env.is_focused(window, cx)
            || self
                .in_view
                .values()
                .any(|field| field.read(cx).focus_handle(cx).is_focused(window))
    }
}

impl AppState {
    pub(crate) fn has_something_waiting(&self, page: Page, is_adding_a_device: bool) -> bool {
        match page {
            Page::Devices => self.a_device_needs_you(is_adding_a_device),
            Page::Extensions => meh_client::extensions::one_needs_setup(&self.index),
            Page::Skills => {
                let mut sources = meh_client::skills::sources(&self.index).into_iter();
                sources.any(|source| source.is.review.is_some())
            }
            _ => false,
        }
    }
}

impl Shell {
    pub fn arrive_at_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.at.page() != Some(Page::Extensions) {
            self.fields.searches.remove(Page::Extensions.name());
        }
        match self.at {
            At::KeyModels(_) => {
                self.fields.searches.remove(profiles::SEARCH);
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
                let is_own_save = *last_saved == value;
                if is_own_save || held.field.read(cx).value().trim() == *last_saved {
                    *held.save.borrow_mut() = Box::new(save);
                    if !is_own_save {
                        value.clone_into(&mut last_saved);
                        let value = value.to_owned();
                        held.field
                            .update(cx, |field, cx| field.set_value(value, window, cx));
                    }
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
        let last_saved = Rc::new(RefCell::new(value.clone()));
        let (last, just_saved) = (last_saved.clone(), Rc::new(Cell::new(false)));
        let is_saved = just_saved.clone();
        let save: Rc<RefCell<SaveField>> = Rc::new(RefCell::new(Box::new(save)));
        let on_save = save.clone();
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
                    on_save.borrow()(shell, now, window, cx);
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
                save,
                last_saved,
                last_shared: value,
                just_saved,
            },
        );
        input
    }

    pub fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let at = self.at;
        let (hub, is_adding) = (self.hub.read(cx), self.is_adding_a_device());
        let tabs =
            Page::ALL.map(|page| {
                let waits = hub.has_something_waiting(page, is_adding);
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
            At::Profile(id) => self.render_profile(id, window, cx),
            At::KeyModels(key) => self.render_models_page(key, window, cx),
            At::Settings(Page::Projects) => self.render_projects(window, cx),
            At::Settings(Page::Connectors) => self.render_connectors(window, cx),
            At::Connector(id) => self.render_connector(id, cx),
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

impl Shell {
    pub fn field_row(
        &self,
        row: Row,
        key: Option<&str>,
        input: ui::Field,
        window: &Window,
        cx: &App,
    ) -> Row {
        let name = row.name().clone();
        let input = input.aria_label(name.clone()).code();
        let note = key.and_then(|key| self.field_note(key, window, cx));
        let field = ui_inspector::field(name, input).w(FIELD_WIDTH).max_w_full();
        row.show_some(note).control(field)
    }

    pub fn field_note(&self, key: &str, window: &Window, cx: &App) -> Option<Div> {
        let note = match self.fields.standing(key, window, cx)? {
            Standing::Saved => ui::done("Saved", cx),
            Standing::Unsaved => ui::quiet("Press Enter to save", cx).into_any_element(),
        };
        Some(div().flex_none().text_size(ui::text::CONTROL).child(note))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::views::PageHistoryEntry;
    use meh_proto::id::ProjectId;
    use serde_json::json;
    use std::prelude::v1::test;

    #[cfg(target_os = "linux")]
    #[test]
    fn saved_field_tracks_its_own_saves_but_keeps_the_base_of_a_draft() {
        const NAME: &str =
            "settings::tests::saved_field_tracks_its_own_saves_but_keeps_the_base_of_a_draft";
        crate::linux::mock_shell::runs_in_a_window(
            NAME,
            Default::default(),
            async |shell, window, cx| {
                let saves = Rc::new(RefCell::new(Vec::new()));
                let show = |cx: &mut AsyncApp, shared: &'static str| {
                    let saves = saves.clone();
                    window
                        .update(cx, |_, window, cx| {
                            shell.update(cx, |shell, cx| {
                                shell.saved_field(
                                    "server",
                                    shared,
                                    "",
                                    move |_, typed, _, _| {
                                        saves.borrow_mut().push((shared, typed));
                                    },
                                    window,
                                    cx,
                                );
                                shell.fields.held["server"].field.clone()
                            })
                        })
                        .unwrap()
                };
                let field = show(cx, "first");
                let type_in = |cx: &mut AsyncApp, text: &'static str| {
                    window
                        .update(cx, |_, window, cx| {
                            field.update(cx, |input, cx| input.set_value(text, window, cx));
                        })
                        .unwrap();
                };
                let save = |cx: &mut AsyncApp| {
                    field.update(cx, |_, cx| cx.emit(InputEvent::Blur));
                };

                type_in(cx, "second");
                save(cx);
                show(cx, "second");
                type_in(cx, "");
                save(cx);
                type_in(cx, "third");
                show(cx, "");
                save(cx);
                show(cx, "third");
                type_in(cx, "draft");
                show(cx, "someone else");
                save(cx);

                assert_eq!(
                    *saves.borrow(),
                    [
                        ("first", "second".to_owned()),
                        ("second", String::new()),
                        ("", "third".to_owned()),
                        ("third", "draft".to_owned()),
                    ]
                );
            },
        );
    }

    #[test]
    fn an_icon_still_uploading_stays_busy_when_you_leave_its_page() {
        let (uploads, failed) = (ProjectId::made_at(1), ProjectId::made_at(2));
        let mut fields = Fields::default();
        let work = |busy| ProjectIconWork {
            busy,
            message: None,
            generation: 1,
        };
        let busy = Some(ProjectIconBusy::Uploading);
        fields.project_icons = [(uploads, work(busy)), (failed, work(None))].into();
        let after = fields.start_over().project_icons;
        assert_eq!(after.into_keys().collect::<Vec<_>>(), [uploads]);
    }

    #[test]
    fn start_over_preserves_account_page_navigation_across_page_arrival() {
        let mut fields = Fields::default();
        fields.account_nav.history.push(PageHistoryEntry {
            page: None,
            at: Some(json!({"view": "investigation"})),
            scroll: -120.0,
            label: Some("Investigations".into()),
            takes_a_step: true,
            landed_page: Some("traces".parse().unwrap()),
            landed_at: Some(json!({"traceId": "abc"})),
        });
        fields.account_nav.pending_at = Some(Some(json!({"traceId": "abc"})));
        fields.account_nav.pending_step = Some(true);
        fields.account_nav.pending_scroll = Some(-48.0);

        let after = fields.start_over();
        assert!(!after.account_nav.history.is_empty());
        assert_eq!(
            after.account_nav.pending_at,
            Some(Some(json!({"traceId": "abc"})))
        );
        assert_eq!(after.account_nav.pending_step, Some(true));
        assert_eq!(after.account_nav.pending_scroll, Some(-48.0));

        let mut cleared = after;
        cleared.account_nav.clear();
        assert!(cleared.account_nav.history.is_empty());
        assert_eq!(cleared.account_nav.pending_at, None);
        assert_eq!(cleared.account_nav.pending_step, None);
        assert_eq!(cleared.account_nav.pending_scroll, None);
    }
}
