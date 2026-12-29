mod details;
mod tasks;

use self::tasks::Up;
pub(crate) use self::tasks::render_pull_request_row;
use crate::{
    overlays::{Kind, Line},
    shell::Shell,
    tab_drag::DragFrom,
    theme::{AppTheme, MONO, button_ground, button_pointed_at, look},
    ui::{self, Ring as _},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    formatting,
    overview::{self, Buttons, NOTHING_YET, Row, icon_or_puzzle},
    spaces,
    tabs::{Key, Tab, is_same_key, read_url},
    views::CHANGE,
};
use meh_link::api::SpaceSummary;
use meh_proto::{
    artifact::Artifact,
    id::SpaceId,
    pr::PULL_REQUEST_PANEL,
    ui::{Glance, Tab as Plugin},
};
use serde_json::Value;
use std::fmt::Display;

pub(crate) const BESIDE_A_ROW: f32 = 8.;
const ALL_PANELS: &str = "all-panels";

pub(super) struct OpenRow {
    pub tab: Tab,
    pub more: String,
    pub when: String,
    pub is_new: bool,
    pub trailing: Option<AnyElement>,
}

impl Shell {
    pub fn render_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let new_items = self.side_news(cx);
        let up = self.what_is_up(cx);
        let changes = self.that_opens(CHANGE, cx);
        let (say, tools) = self.without_a_place(changes.as_ref());
        let tools = self.render_buttons(&tools, &new_items, window, cx);
        let say: Vec<_> = say
            .into_iter()
            .map(|it| {
                let is_new = has_new_key(&new_items, &Key::Tool(it.id.clone()));
                self.render_glance(it, is_new, window, cx)
            })
            .collect();
        let work = self.render_work(changes.as_deref(), window, cx);
        let running = self.render_running(&up, &new_items, window, cx);
        let subthreads = self.render_subthreads(cx);
        let made = self.render_made(&up, &new_items, window, cx);
        let is_empty = work.is_none()
            && running.is_none()
            && subthreads.is_none()
            && made.is_none()
            && say.is_empty();
        let trouble = self.side_trouble(cx);
        let is_a_space = self.space_shown(cx).is_some();
        let is_empty =
            is_empty && !is_a_space && trouble.is_none() && self.newest_things().here().is_some();
        let is_heard = self.has_heard_of_panels(cx);
        let (tools, only_its_own) = match is_heard {
            true => (tools, None),
            false => (None, tools.filter(|_| is_a_space)),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .px(px(16.))
            .pb(px(18.))
            .children(only_its_own)
            .when(is_heard, |body| {
                body.children(tools)
                    .children(work)
                    .children(running)
                    .children(subthreads)
                    .children(made)
                    .when(!say.is_empty(), |body| body.child(list(say)))
                    .when(is_empty, |body| {
                        let nothing = ui::quiet(NOTHING_YET, cx);
                        body.child(nothing.py(px(36.)).flex().justify_center())
                    })
            })
            .children(trouble.map(|trouble| ui::quiet(trouble, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::vertical_scroll("overview-body", &self.side.overview_scroll, body).flex_1())
            .children(self.render_details(&up, window, cx))
            .into_any_element()
    }

    fn without_a_place(&self, changes: Option<&String>) -> (Vec<&Plugin>, Vec<&Plugin>) {
        let has_a_place = |plugin: &&Plugin| {
            plugin.below
                || plugin.id == PULL_REQUEST_PANEL
                || plugin.url.is_some()
                || Some(&plugin.id) == changes
        };
        let others = self.side.there.tabs.iter().filter(|it| !has_a_place(it));
        others.partition(|it| it.glance.is_some())
    }

    fn render_buttons(
        &self,
        tools: &[&Plugin],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let opened = self.hub.read(cx).index.panels_opened.clone();
        let Buttons { panels, all } = overview::buttons(tools, &opened.unwrap_or_default());
        let hidden_has_new = tools.iter().any(|tool| {
            !panels.iter().any(|shown| shown.id == tool.id)
                && has_new_key(new_items, &Key::Tool(tool.id.clone()))
        });
        let mut its = self.render_space_buttons(window, cx);
        its.extend(panels.into_iter().map(|it| {
            let is_new = has_new_key(new_items, &Key::Tool(it.id.clone()));
            self.render_tool_button(it, is_new, window, cx)
        }));
        its.extend(all.map(|says| {
            button(ALL_PANELS, "layout-grid", says, hidden_has_new, cx)
                .relative()
                .child(self.spots.record(ALL_PANELS.into()))
                .on_click(cx.listener(|shell, _, window, cx| {
                    let at = shell.spots.menu_from_the_left(ALL_PANELS);
                    shell.show_list(Kind::Panels(at), window, cx);
                }))
                .into_any_element()
        }));
        let has_some = !its.is_empty();
        has_some.then(|| div().flex().flex_wrap().gap(px(6.)).children(its))
    }

    pub(super) fn space_shown(&self, cx: &App) -> Option<(SpaceId, SpaceSummary)> {
        let index = &self.hub.read(cx).index;
        let (space, its) = spaces::of_thread(index, self.side.thread?)?;
        Some((space, its.clone()))
    }

    fn render_space_buttons(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let panels = self.space_shown(cx).map(|(_, its)| spaces::panels(&its));
        let panels = panels.into_iter().flatten();
        let buttons = panels.map(|panel| {
            let tab = Tab::space(panel);
            let name = panel.name();
            let group = SharedString::from(format!("space-panel-group-{name}"));
            let in_tab = tab.clone();
            let to_tab = open_in_tab_button(
                SharedString::from(format!("space-panel-tab-{name}")),
                group.clone(),
                &self.holes,
                cx,
            )
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.open_tab_where(in_tab.clone(), true, window, cx);
            }));
            let drag =
                self.make_dragged_tab(tab.clone(), DragFrom::Overview, None, None, window, cx);
            let id = SharedString::from(format!("space-panel-{name}"));
            button(id, panel.icon(), name.to_owned(), false, cx)
                .relative()
                .group(group)
                .child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(to_tab),
                )
                .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                    let in_tab = event.modifiers().secondary(cx);
                    shell.open_tab_where(tab.clone(), in_tab, window, cx);
                }))
                .when_some(drag, |button, drag| {
                    button.on_drag(drag, self.tab_drag_constructor(cx))
                })
                .into_any_element()
        });
        buttons.collect()
    }

    pub fn panel_lines(&self, cx: &App) -> Vec<Line> {
        let changes = self.that_opens(CHANGE, cx);
        let (_, tools) = self.without_a_place(changes.as_ref());
        let lines = tools.into_iter().map(|its| {
            let id = its.id.clone();
            Line {
                icon: Some(ui::known_icon(&its.icon)),
                ..Line::new(its.name.clone(), move |shell, window, cx| {
                    shell.open_tool(&id, Value::Null, window, cx);
                })
            }
        });
        lines.collect()
    }

    fn render_made(
        &self,
        up: &[Up],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let is_up = |thing: &Artifact| {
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
        let live = made.live.into_iter().enumerate();
        let live = live.map(|(at, row)| {
            let is_new = has_new_key(new_items, &row.tab.key);
            self.render_shown(("on-screen", at), row, is_new, window, cx)
        });
        let mut rows: Vec<_> = live.collect();
        let things = made.things.into_iter().enumerate();
        rows.extend(things.map(|(at, row)| {
            let is_new = has_new_key(new_items, &row.tab.key);
            self.render_shown(("thing", at), row, is_new, window, cx)
        }));
        if let Some(says) = made.all {
            rows.push(self.render_all(says, all_has_news, window, cx));
        }
        if all.items.is_empty() && self.side_trouble(cx).is_none() {
            let why = self.newest_things().why_not();
            let why = why.map(|why| ui::quiet(why, cx).px(px(BESIDE_A_ROW)));
            rows.extend(why.map(IntoElement::into_any_element));
        }
        (!rows.is_empty()).then(|| section(ui::label(self.shown_by(cx), cx), rows))
    }

    pub(super) fn render_shown(
        &self,
        id: impl Into<ElementId>,
        row: Row,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let when = row.when(formatting::ago);
        let Row { tab, about, .. } = row;
        self.render_opens(
            id,
            OpenRow {
                tab,
                more: about,
                when,
                is_new,
                trailing: None,
            },
            window,
            cx,
        )
        .into_any_element()
    }

    fn render_all(
        &self,
        says: String,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        let drag = self.make_dragged_tab(tab, DragFrom::Overview, None, None, window, cx);
        line("all-of-them", says.clone(), cx)
            .items_center()
            .h(px(32.))
            .child(ui::icon("list").text_color(look.quiet))
            .child(quietly(says, &look))
            .when(is_new, |row| row.child(ui::dot(look.news).size(px(7.))))
            .child(ui::icon("chevron-right").text_color(look.faint))
            .on_click(cx.listener(|shell, event: &ClickEvent, window, cx| {
                shell.open_all_things(event.modifiers().secondary(cx), window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }

    pub(super) fn shown_by(&self, cx: &App) -> String {
        let profiles = &self.hub.read(cx).index.state.profiles;
        let profile = self.profile(cx).and_then(|id| profiles.get(&id));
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

    pub(super) fn render_opens(
        &self,
        id: impl Into<ElementId>,
        open: OpenRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let OpenRow {
            tab,
            more,
            when,
            is_new,
            trailing,
        } = open;
        let look = look(cx);
        let id = id.into();
        let group = SharedString::from(format!("open-{id:?}"));
        let tab_new = tab.clone();
        let to_tab = open_in_tab_button(
            SharedString::from(format!("tab-{id:?}")),
            group.clone(),
            &self.holes,
            cx,
        )
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.open_tab_where(tab_new.clone(), true, window, cx);
        }));
        let has_trailing = trailing.is_some();
        let mut meta = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .when(is_new, |meta| meta.child(ui::dot(look.news).size(px(7.))))
            .child(note(when, &look));
        if !has_trailing {
            meta = meta.group_hover(group.clone(), |style| style.invisible());
        }
        let drag = self.make_dragged_tab(tab.clone(), DragFrom::Overview, None, None, window, cx);
        line(id, tab.name.clone(), cx)
            .relative()
            .group(group)
            .items_center()
            .h(px(32.))
            .child(ui::icon(&tab.icon).text_color(look.quiet))
            .child(name(tab.name.clone()))
            .child(quietly(more, &look))
            .child(meta)
            .map(|row| match trailing {
                Some(trailing) => row.child(to_tab.mr(px(-6.))).child(trailing),
                None => row.child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(to_tab),
                ),
            })
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                shell.open_tab_where(tab.clone(), event.modifiers().secondary(cx), window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
    }

    fn render_tool_button(
        &self,
        plugin: &Plugin,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = plugin.id.clone();
        let id_tab = id.clone();
        let key = SharedString::from(format!("tool-{id}"));
        let group = SharedString::from(format!("tool-group-{id}"));
        let to_tab = open_in_tab_button(
            SharedString::from(format!("tool-tab-{id}")),
            group.clone(),
            &self.holes,
            cx,
        )
        .bg(look(cx).raise_2)
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.open_tool_where(&id_tab, Value::Null, true, window, cx);
        }));
        let drag = self.make_dragged_tab(
            self.plugin_tab(plugin),
            DragFrom::Overview,
            None,
            None,
            window,
            cx,
        );
        button(
            key,
            icon_or_puzzle(&plugin.icon),
            plugin.name.clone(),
            is_new,
            cx,
        )
        .relative()
        .group(group)
        .child(
            div()
                .absolute()
                .right(px(4.))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(to_tab),
        )
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            shell.open_tool_where(
                &id,
                Value::Null,
                event.modifiers().secondary(cx),
                window,
                cx,
            );
        }))
        .when_some(drag, |button, drag| {
            button.on_drag(drag, self.tab_drag_constructor(cx))
        })
        .into_any_element()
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
        let id = plugin.id.clone();
        let id_tab = id.clone();
        let group = SharedString::from(format!("plugin-{id}"));
        let to_tab = open_in_tab_button(
            SharedString::from(format!("plugin-tab-{id}")),
            group.clone(),
            &self.holes,
            cx,
        )
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.open_tool_where(&id_tab, Value::Null, true, window, cx);
        }));
        let meta = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .when(failed, |meta| meta.child(ui::dot(look.failed)))
            .when(!failed && is_new, |meta| {
                meta.child(ui::dot(look.news).size(px(7.)))
            })
            .child(note(says, &look))
            .children(counts.map(|counts| added_and_removed(counts, &look)))
            .group_hover(group.clone(), |style| style.invisible());
        let drag = self.make_dragged_tab(
            self.plugin_tab(plugin),
            DragFrom::Overview,
            None,
            None,
            window,
            cx,
        );
        line(group.clone(), plugin.name.clone(), cx)
            .relative()
            .group(group)
            .items_center()
            .min_h(px(32.))
            .child(ui::icon(icon_or_puzzle(&plugin.icon)).text_color(look.quiet))
            .child(name(plugin.name.clone()))
            .child(quietly(more, &look))
            .child(meta)
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(to_tab),
            )
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                shell.open_tool_where(
                    &id,
                    Value::Null,
                    event.modifiers().secondary(cx),
                    window,
                    cx,
                );
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }
}

pub(crate) fn open_in_tab_button(
    id: impl Into<ElementId>,
    group: SharedString,
    holes: &ui::Holes,
    cx: &App,
) -> Stateful<Div> {
    ui::icon_button(id, "panel-top", "Open in new tab", holes, cx)
        .size(px(22.))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .hide_until_focused(look(cx).focus)
        .group_hover(group, |style| style.opacity(1.))
}

pub(crate) fn has_new_key(new_items: &[Tab], key: &Key) -> bool {
    new_items.iter().any(|item| is_same_key(&item.key, key))
}

fn button(
    id: impl Into<ElementId>,
    icon: &str,
    name: String,
    is_new: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name.clone())
        .tab_index(0)
        .flex()
        .flex_1()
        .min_w(px(110.))
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(32.))
        .px(px(9.))
        .rounded(px(6.))
        .bg(button_ground(&look))
        .text_size(ui::CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(button_pointed_at(&look)))
        .ring(look.focus)
        .child(ui::icon(icon).size(px(14.)).text_color(look.quiet))
        .child(div().min_w_0().truncate().child(name))
        .when(is_new, |button| {
            button.child(ui::dot(look.news).size(px(7.)))
        })
}

pub(super) fn section(head: impl IntoElement, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(head)
        .child(list(rows))
        .into_any_element()
}

fn list(rows: Vec<AnyElement>) -> Div {
    div().flex().flex_col().mx(px(-BESIDE_A_ROW)).children(rows)
}

pub(crate) fn name(name: String) -> Div {
    div()
        .flex_none()
        .max_w(relative(0.6))
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .child(name)
}

pub(crate) fn quietly(words: String, look: &AppTheme) -> Div {
    let words = div().truncate().text_color(look.quiet).child(words);
    div().flex_1().min_w_0().child(words)
}

pub(crate) fn note(words: String, look: &AppTheme) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .text_color(look.faint)
        .child(words)
}

pub fn added_and_removed((added, removed): (impl Display, impl Display), look: &AppTheme) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(6.))
        .font_family(MONO)
        .text_size(px(12.))
        .child(div().text_color(look.added).child(format!("+{added}")))
        .child(div().text_color(look.removed).child(format!("−{removed}")))
}

fn row(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .gap(px(12.))
        .px(px(7.))
        .rounded(px(6.))
        .text_size(ui::CONTROL)
        .line_height(px(20.))
}

pub(crate) fn clickable(row: Stateful<Div>, name: String, look: &AppTheme) -> Stateful<Div> {
    row.role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}

pub(crate) fn arrow(is_open: bool, look: &AppTheme) -> Svg {
    let name = match is_open {
        true => "chevron-down",
        false => "chevron-right",
    };
    ui::icon(name).size(px(12.)).text_color(look.faint)
}

pub(crate) fn line(id: impl Into<ElementId>, name: String, cx: &App) -> Stateful<Div> {
    clickable(row(id), name, &look(cx))
}
