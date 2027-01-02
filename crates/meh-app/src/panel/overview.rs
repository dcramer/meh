mod artifacts;
mod context;
mod details;
mod parts;
mod placement;
mod space;
mod tasks;
#[cfg(all(test, target_os = "linux"))]
mod window_tests;

pub(super) use self::artifacts::ArtifactsShown;
pub(super) use self::parts::{OverviewRow, OverviewSection, Tone, section_action, thread_dot};
pub(crate) use self::placement::OverviewPopover;
pub(crate) use self::tasks::render_pull_request_row;
use self::{
    parts::{dot, sections},
    tasks::Up,
};
use super::layout::{AROUND, TOP_INSET};
use crate::{
    shell::Shell,
    tab_drag::DragFrom,
    theme::look,
    ui::{self, sentence},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::tabs::Pane;
use meh_client::{
    formatting, local_host,
    overview::{self, NOTHING_YET, Row, icon_or_puzzle},
    query::Shows,
    tabs::{Key, Tab, is_same_key, read_url},
    views::{CHANGE, FILE},
};
use meh_proto::{
    pr::PULL_REQUEST_PANEL,
    shown_item::ShownItem,
    thread::State,
    ui::{Glance, Tab as Plugin},
};
use serde_json::Value;

const OTHER_PANELS: &str = "Other panels";

struct OverviewBlocks<T> {
    subthreads: Option<T>,
    work: Option<T>,
    running: Option<T>,
    space_docs: Option<T>,
    artifacts: Option<T>,
    automations: Option<T>,
    made: Option<T>,
    other_panels: Option<T>,
}

impl<T> OverviewBlocks<T> {
    fn in_order(self) -> Vec<T> {
        [
            self.subthreads,
            self.work,
            self.running,
            self.space_docs,
            self.artifacts,
            self.automations,
            self.made,
            self.other_panels,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[derive(Clone, Debug, Default)]
struct WhenBlank {
    is_starting: bool,
    why_not_starting: Option<String>,
    has_trouble: bool,
    is_working: bool,
    has_context: bool,
    has_heard_of_things: bool,
    panels: PanelsAre,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum PanelsAre {
    #[default]
    Here,
    Coming,
    Slow,
    Not(String),
}

impl WhenBlank {
    fn says(self) -> Option<String> {
        if self.is_starting {
            let says = self.why_not_starting;
            return Some(says.unwrap_or_else(|| "Starting…".to_owned()));
        }
        if self.has_trouble || self.is_working || self.has_context {
            return None;
        }
        match self.panels {
            PanelsAre::Coming => None,
            PanelsAre::Slow => Some("Loading…".to_owned()),
            PanelsAre::Not(why) => Some(sentence(&why)),
            PanelsAre::Here => self.has_heard_of_things.then(|| NOTHING_YET.to_owned()),
        }
    }
}

impl Shell {
    pub fn render_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.side.subthreads.open {
            return self.render_all_subthreads(window, cx);
        }
        let OverviewParts { items, footer } = self.overview_parts(window, cx);
        let body = overview_body(items).pt(px(TOP_INSET)).pb(px(AROUND));
        let body = ui::vertical_scroll("overview-body", &self.side.overview_scroll, body).flex_1();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .children(render_footer(footer, cx).map(|footer| footer.max_h(relative(0.75))))
            .into_any_element()
    }

    fn overview_parts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> OverviewParts {
        self.side.newest.are_drawn();
        self.side.panels.are_drawn();
        if let Some(look) = &self.side.info_look {
            look.now();
        }
        let new_items = self.side_news(cx);
        let up = self.what_is_up(cx);
        let changes = self.that_opens(CHANGE, cx);
        let space_docs = self.render_space_documents(window, cx);
        let with_glance = self.panels_with_glance(changes.as_ref(), cx);
        let blocks = OverviewBlocks {
            subthreads: self.render_subthreads(window, cx),
            work: self.render_work(changes.as_deref(), window, cx),
            running: self.render_running(&up, &new_items, window, cx),
            space_docs,
            artifacts: self.render_artifacts(window, cx),
            automations: self.render_space_automations(window, cx),
            made: self.render_made(&up, &new_items, window, cx),
            other_panels: self.render_other_panels(&with_glance, &new_items, window, cx),
        };
        let mut items = blocks.in_order();
        let context = self.render_context(cx);
        if items.is_empty() {
            let says = self.when_blank(context.is_some(), cx).says();
            items.extend(says.map(|says| {
                ui::quiet(says, cx)
                    .py(px(36.))
                    .flex()
                    .justify_center()
                    .into_any_element()
            }));
        }
        let thread = self.side.thread;
        let place = thread.and_then(|thread| self.render_where_it_runs(thread, cx));
        items.splice(0..0, place);
        let trouble = self.side_trouble(cx);
        items.extend(trouble.map(|trouble| ui::quiet(trouble, cx).into_any_element()));
        let details = self.render_details(&up, window, cx);
        let footer = [
            context.map(IntoElement::into_any_element),
            details.map(IntoElement::into_any_element),
        ];
        OverviewParts {
            items,
            footer: footer.into_iter().flatten().collect(),
        }
    }

    fn when_blank(&self, has_context: bool, cx: &App) -> WhenBlank {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let away = listed.filter(|it| !index.device(it.worker).is_online());
        let panels = match self.side.panels() {
            _ if self.why_no_views(cx).is_some() => PanelsAre::Here,
            Shows::Here { .. } => PanelsAre::Here,
            Shows::NotYet { is_slow: false } | Shows::Before { is_slow: false, .. } => {
                PanelsAre::Coming
            }
            Shows::NotYet { is_slow: true } | Shows::Before { is_slow: true, .. } => {
                PanelsAre::Slow
            }
            Shows::Not { why } => PanelsAre::Not(why),
        };
        WhenBlank {
            is_starting: !self.has_started(cx),
            why_not_starting: away
                .map(|it| format!("{} is offline.", index.state.device_name(it.worker))),
            has_trouble: self.side_trouble(cx).is_some(),
            is_working: listed.is_some_and(|it| it.status.state() == State::Working),
            has_context,
            has_heard_of_things: self.newest_things().here().is_some(),
            panels,
        }
    }

    fn panels_with_glance(&self, changes: Option<&String>, cx: &App) -> Vec<&Plugin> {
        let hidden_file_tool = self.hidden_file_tool(cx);
        let has_a_place = |plugin: &&Plugin| {
            plugin.below
                || plugin.id == PULL_REQUEST_PANEL
                || plugin.url.is_some()
                || Some(&plugin.id) == changes
                || Some(&plugin.id) == hidden_file_tool.as_ref()
        };
        let others = self.side.there.tabs.iter().filter(|it| !has_a_place(it));
        others.filter(|it| it.glance.is_some()).collect()
    }

    pub(super) fn hidden_file_tool(&self, cx: &App) -> Option<String> {
        self.space_shown(cx)
            .is_some_and(|(_, its)| !its.unavailable)
            .then(|| self.that_opens(FILE, cx))
            .flatten()
    }

    fn render_made(
        &self,
        up: &[Up],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let is_up = |thing: &ShownItem| {
            up.iter().any(|up| {
                up.opens
                    .as_ref()
                    .is_some_and(|tab| is_same_key(&tab.key, &Tab::thing(thing).key))
            })
        };
        let all = &self.side.things;
        let icon_of = |by: &str| self.icon_of_screens(by, cx);
        let made = overview::made(all, &self.side.on_screen, is_up, icon_of);
        let shown_keys: Vec<_> = made
            .things
            .iter()
            .map(|row| row.tab.key.clone())
            .chain(
                up.iter()
                    .filter_map(|up| up.opens.as_ref().map(|t| t.key.clone())),
            )
            .collect();
        let all_has_news = new_items.iter().any(|item| {
            matches!(item.key, Key::Block { .. } | Key::Page(_))
                && !shown_keys.iter().any(|shown| is_same_key(shown, &item.key))
        });
        let mut rows: Vec<_> = made
            .live
            .into_iter()
            .chain(made.things)
            .map(|row| {
                let is_new = has_new_key(new_items, &row.tab.key);
                self.render_shown(row, is_new, window, cx)
            })
            .collect();
        let all_action = made
            .all
            .map(|says| self.render_all(says, all_has_news, window, cx));
        if all.items.is_empty() && self.side_trouble(cx).is_none() {
            let why = self.newest_things().why_not();
            rows.extend(why.map(|why| {
                ui::quiet(sentence(&why), cx)
                    .px(px(ui::LIST_ROW_SIDES))
                    .into_any_element()
            }));
        }
        if rows.is_empty() && all_action.is_none() {
            return None;
        }
        let section = OverviewSection::new(self.shown_by(cx));
        let section = match all.items.len() {
            0 => section,
            count => section.count(count),
        };
        Some(section.action(all_action).rows(rows).render(cx))
    }

    fn render_shown(
        &self,
        row: Row,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let when = row.when(formatting::ago);
        let Row { tab, about, .. } = row;
        let about = local_host::shown_text(self.local_host(cx).as_ref(), &tab.key, &about);
        let id = SharedString::from(format!("shown-{}", tab_id(&tab.key)));
        let drawn = OverviewRow::new(id, self.tab_title(&tab, cx))
            .icon(&tab.icon, cx)
            .detail(about)
            .meta(is_new.then(|| dot(look(cx).news)))
            .note(when, cx)
            .pressable(cx);
        self.opens_tab(drawn, tab, window, cx).into_any_element()
    }

    fn render_all(
        &self,
        says: String,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        let drag = self.make_dragged_tab(tab, DragFrom::Overview, None, None, window, cx);
        section_action("all-of-them", says, is_new, cx)
            .on_click(cx.listener(|shell, event: &ClickEvent, window, cx| {
                shell.open_all_things(event.modifiers().secondary(cx), window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }

    fn render_other_panels(
        &self,
        panels: &[&Plugin],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = panels.iter().map(|plugin| {
            let is_new = has_new_key(new_items, &Key::Tool(plugin.id.clone()));
            self.render_glance(plugin, is_new, window, cx)
        });
        let rows: Vec<_> = rows.collect();
        let has_some = !rows.is_empty();
        has_some.then(|| OverviewSection::new(OTHER_PANELS).rows(rows).render(cx))
    }

    fn render_glance(
        &self,
        plugin: &Plugin,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let Glance {
            says,
            counts,
            more,
            failed,
        } = plugin.glance.clone().unwrap_or_default();
        let mark = match (failed, is_new) {
            (true, _) => Some(look.failed),
            (false, true) => Some(look.news),
            (false, false) => None,
        };
        let id = SharedString::from(format!("plugin-{}", plugin.id));
        let row = OverviewRow::new(id, plugin.name.clone())
            .icon(icon_or_puzzle(&plugin.icon), cx)
            .detail(more)
            .meta(mark.map(dot))
            .note(says, cx)
            .meta(counts.map(|counts| ui::added_and_removed(counts, &look)))
            .pressable(cx);
        self.opens_tool(row, plugin, window, cx).into_any_element()
    }

    pub(super) fn shown_by(&self, cx: &App) -> String {
        let profiles = &self.hub.read(cx).index.state.profiles;
        let profile = self
            .profile(Pane::Main, cx)
            .and_then(|id| profiles.get(&id));
        overview::shown_by(profile)
    }

    pub(super) fn plugin_tab(&self, plugin: &Plugin) -> Tab {
        if let Some(url) = plugin.url.as_deref().and_then(read_url) {
            self.side.tab_for(&url)
        } else {
            Tab::new(
                Key::Tool(plugin.id.clone()),
                &plugin.name,
                icon_or_puzzle(&plugin.icon),
            )
        }
    }

    fn opens_tab(
        &self,
        it: Stateful<Div>,
        tab: Tab,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let drag = self.make_dragged_tab(tab.clone(), DragFrom::Overview, None, None, window, cx);
        it.on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            shell.open_tab_where(tab.clone(), event.modifiers().secondary(cx), window, cx);
        }))
        .when_some(drag, |it, drag| {
            it.on_drag(drag, self.tab_drag_constructor(cx))
        })
    }

    fn opens_tool(
        &self,
        it: Stateful<Div>,
        plugin: &Plugin,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = plugin.id.clone();
        let tab = self.plugin_tab(plugin);
        let drag = self.make_dragged_tab(tab, DragFrom::Overview, None, None, window, cx);
        it.on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            let expanded = event.modifiers().secondary(cx);
            shell.open_tool_where(&id, Value::Null, expanded, window, cx);
        }))
        .when_some(drag, |it, drag| {
            it.on_drag(drag, self.tab_drag_constructor(cx))
        })
    }
}

pub(crate) fn has_new_key(new_items: &[Tab], key: &Key) -> bool {
    new_items.iter().any(|item| is_same_key(&item.key, key))
}

struct OverviewParts {
    items: Vec<AnyElement>,
    footer: Vec<AnyElement>,
}

fn overview_body(items: Vec<AnyElement>) -> Div {
    sections(items).px(px(AROUND))
}

fn render_footer(footer: Vec<AnyElement>, cx: &App) -> Option<Div> {
    (!footer.is_empty()).then(|| {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .border_t_1()
            .border_color(look(cx).line)
            .children(footer)
    })
}

fn tab_id(key: &Key) -> String {
    serde_json::to_string(key).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn every_kind_of_thread_has_its_sections_in_one_order() {
        let of_a_space = OverviewBlocks {
            subthreads: Some("subthreads"),
            work: Some("work"),
            running: Some("running"),
            space_docs: Some("space docs"),
            artifacts: Some("artifacts"),
            automations: Some("automations"),
            made: Some("made"),
            other_panels: Some("other panels"),
        };
        let all = of_a_space.in_order();
        assert_eq!(
            all,
            [
                "subthreads",
                "work",
                "running",
                "space docs",
                "artifacts",
                "automations",
                "made",
                "other panels",
            ]
        );
        let of_a_project = OverviewBlocks {
            subthreads: Some("subthreads"),
            work: Some("work"),
            running: None,
            space_docs: None,
            artifacts: Some("artifacts"),
            automations: None,
            made: Some("made"),
            other_panels: None,
        };
        let its = of_a_project.in_order();
        assert_eq!(its, ["subthreads", "work", "artifacts", "made"]);
    }

    #[test]
    fn a_blank_overview_says_why_only_once_thats_known() {
        let settled = WhenBlank {
            has_heard_of_things: true,
            ..WhenBlank::default()
        };
        let says = |change: fn(&mut WhenBlank)| {
            let mut its = settled.clone();
            change(&mut its);
            its.says()
        };
        assert_eq!(says(|_| {}).as_deref(), Some(NOTHING_YET));
        assert_eq!(says(|it| it.is_working = true), None);
        assert_eq!(says(|it| it.has_context = true), None);
        assert_eq!(says(|it| it.has_trouble = true), None);
        assert_eq!(says(|it| it.has_heard_of_things = false), None);
        assert_eq!(says(|it| it.panels = PanelsAre::Coming), None);
        assert_eq!(
            says(|it| it.panels = PanelsAre::Slow).as_deref(),
            Some("Loading…")
        );
        assert_eq!(
            says(|it| it.panels = PanelsAre::Not("it's too old".into())).as_deref(),
            Some("It's too old.")
        );
        assert_eq!(
            says(|it| it.is_starting = true).as_deref(),
            Some("Starting…")
        );
        let offline = says(|it| {
            it.is_starting = true;
            it.why_not_starting = Some("atlas is offline.".into());
        });
        assert_eq!(offline.as_deref(), Some("atlas is offline."));
    }
}
