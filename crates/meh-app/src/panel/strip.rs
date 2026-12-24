use crate::{
    look::look,
    names::Named as _,
    shell::Shell,
    ui::{self, Lit as _, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    pull_request::Tone,
    tabs::{Key, Tab},
};
use meh_proto::pr::{PULL_REQUEST_PANEL, PrId};
use std::cell::Cell;

const WIDEST: f32 = 148.;
const ONLY_AN_ICON: f32 = 34.;
const ROOM_FOR_WORDS: f32 = 88.;
const BETWEEN: f32 = 2.;
const AROUND: f32 = 124.;

#[derive(Default)]
pub struct Strip {
    scroll: ScrollHandle,
    last: Cell<(Option<usize>, f32)>,
}

impl Strip {
    fn keep_in_sight(&self, tab: Option<usize>, panel: f32) {
        if self.last.replace((tab, panel)) != (tab, panel)
            && let Some(tab) = tab
        {
            self.scroll.scroll_to_item(tab);
        }
    }
}

fn width_of_each(panel: f32, tabs: usize) -> f32 {
    let tabs = tabs.max(1) as f32;
    let room = panel - AROUND - BETWEEN * (tabs - 1.);
    (room / tabs).floor().clamp(ONLY_AN_ICON, WIDEST)
}

impl Shell {
    pub fn render_strip(&self, panel: f32, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let width = width_of_each(panel, self.side.tabs.open.len());
        let at_home = self.side.tabs.at.is_none();
        let home = ui::icon_button("overview", "layout-grid", "Overview", &self.holes, cx)
            .occlude()
            .when(at_home, |home| home.bg(look.raise_3).aria_selected(true))
            .on_click(cx.listener(|shell, _, window, cx| shell.open_overview(window, cx)));
        let tabs = &self.side.tabs;
        let at = tabs
            .open
            .iter()
            .position(|it| Some(&it.key) == tabs.at.as_ref());
        self.side.strip.keep_in_sight(at, panel);
        let tabs = tabs.open.iter();
        let tabs: Vec<_> = tabs.map(|tab| self.render_tab(tab, width, cx)).collect();
        let (icon, name) = if self.side.wide {
            ("minimize-2", "Back to the side")
        } else {
            ("maximize-2", "Fill the window")
        };
        let wide = ui::icon_button("side-wide", icon, name, &self.holes, cx)
            .occlude()
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.side.wide = !shell.side.wide;
                cx.notify();
            }));
        let hide = "Hide the side panel";
        let hide = ui::icon_button("side", "panel-right", hide, &self.holes, cx)
            .occlude()
            .on_click(cx.listener(|shell, _, window, cx| shell.close_side(window, cx)));
        let why_old = self.side.why_old();
        let why_old = why_old.map(|why| ui::why_old(why, &self.holes, cx).pl(px(6.)));
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(4.))
            .child(home)
            .child(
                div()
                    .id("tabs")
                    .occlude()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(BETWEEN))
                    .overflow_x_scroll()
                    .track_scroll(&self.side.strip.scroll)
                    .children(tabs),
            )
            .child(div().flex_1().min_w_0().children(why_old))
            .child(wide)
            .child(hide)
            .into_any_element()
    }

    fn pull_request_in(&self, key: &Key, cx: &App) -> Option<(&'static str, Tone)> {
        let all = self.pull_requests(self.side.thread?, cx)?;
        match key {
            Key::Tool(id) if id == PULL_REQUEST_PANEL => Some((all.icon, all.tone)),
            Key::PullRequest(id) => {
                let mut each = all.each.into_iter();
                let its = each.find(|pr| PrId::of_url(&pr.url).as_ref() == Some(id))?;
                Some((its.icon, its.tone))
            }
            _ => None,
        }
    }

    fn render_tab(&self, tab: &Tab, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let on = self.side.tabs.at.as_ref() == Some(&tab.key);
        let has_words = width >= ROOM_FOR_WORDS;
        let id = SharedString::from(format!("tab-{:?}", tab.key));
        let pr = self.pull_request_in(&tab.key, cx);
        let plugin = match &tab.key {
            Key::Tool(id) => self.side.plugin(id),
            _ => None,
        };
        let called = plugin.map_or(&tab.name, |plugin| &plugin.name);
        let glance = plugin.and_then(|it| it.glance.as_ref());
        let mark = if glance.is_some_and(|glance| glance.failed && pr.is_none()) {
            Some(look.failed)
        } else {
            self.has_news(&tab.key, cx).then_some(look.news)
        };
        let mark = mark.map(|colour| {
            ui::dot(colour)
                .size(px(6.))
                .absolute()
                .top(px(-2.))
                .right(px(-3.))
        });
        let ink = if on { look.text } else { look.quiet };
        let back = if on { look.raise_3 } else { look.raise_2 };
        let icon = div()
            .relative()
            .flex_none()
            .child(match &pr {
                Some((icon, tone)) => ui::pr(icon, *tone, &look).size(px(14.)),
                None => ui::icon(&tab.icon).size(px(14.)).text_color(ink),
            })
            .children(mark);
        let shut = {
            let (key, name) = (tab.key.clone(), format!("Close {called}"));
            let shut = div()
                .id(SharedString::from(format!("shut-{id}")))
                .role(Role::Button)
                .named(name)
                .tab_index(0)
                .absolute()
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(px(5.))
                .bg(back)
                .cursor_pointer()
                .ring(look.focus)
                .hover(|style| style.text_color(look.text))
                .child(ui::icon("x").size(px(12.)).text_color(ink))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.close_tab(&key, window, cx);
                }));
            let shut = if has_words {
                shut.right(px(4.))
            } else {
                shut.left(px((width - 22.) / 2.))
            };
            let is_plain = on && has_words;
            shut.when(!is_plain, |shut| {
                shut.hide_until_focused(look.focus)
                    .group_hover(id.clone(), |shut| shut.opacity(1.))
            })
        };
        let can_shut = has_words || on;
        let (picked, shuts) = (tab.key.clone(), tab.key.clone());
        div()
            .id(id.clone())
            .group(id)
            .role(Role::Button)
            .named(called.clone())
            .tab_index(0)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .h(px(28.))
            .w(px(width))
            .px(px(9.))
            .rounded(px(6.))
            .text_size(ui::CONTROL)
            .text_color(ink)
            .cursor_pointer()
            .lit(on.then_some(look.raise_3), look.raise_2)
            .ring(look.focus)
            .tooltip(ui::tip(called.clone(), &self.holes))
            .child(icon)
            .when(!has_words, |line| line.justify_center())
            .when(has_words, |line| {
                line.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(on, |name| name.pr(px(14.)))
                        .child(called.clone()),
                )
            })
            .when(can_shut, |line| line.child(shut))
            .on_click(cx.listener(move |shell, _, window, cx| shell.pick_tab(&picked, window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |shell, _, window, cx| shell.close_tab(&shuts, window, cx)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn tabs_shrink_to_icons_before_any_is_cut_off() {
        assert_eq!(width_of_each(440., 1), WIDEST);
        assert_eq!(width_of_each(440., 2), WIDEST);
        let widths = [3, 4, 5, 7].map(|tabs| width_of_each(440., tabs));
        assert!(widths.is_sorted_by(|a, b| a > b), "{widths:?}");
        for tabs in 1..=7 {
            let each = width_of_each(440., tabs);
            let all = each * tabs as f32 + BETWEEN * (tabs as f32 - 1.);
            assert!(all <= 440. - AROUND, "{tabs} tabs take {all}");
        }
        assert_eq!(width_of_each(440., 40), ONLY_AN_ICON);
        assert_eq!(width_of_each(300., 0), WIDEST);
    }
}
