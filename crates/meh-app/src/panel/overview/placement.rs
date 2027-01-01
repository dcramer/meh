use super::{OverviewParts, overview_body, render_footer};
use crate::{
    overlays::Overlay,
    panel::{layout::AROUND, subthreads::AllSubthreads},
    shell::{At, Shell},
    theme::look,
    ui,
    ui_inspector::Named as _,
};
use gpui_kit::{component::FocusTrapElement as _, prelude::FluentBuilder as _, *};
use meh_client::tabs::{Key, SplitOpen, Tab};

pub(crate) const DOCKED_WIDTH: f32 = 300.;
const ROOM_TO_DOCK: f32 = 1160.;
const ROOM_TO_DOCK_BESIDE_A_SPLIT: f32 = 1420.;
const POPOVER_WIDTH: Pixels = px(340.);
const MOST_OF_THE_WINDOW: f32 = 0.7;
const BUTTON: &str = "overview-button";

pub(crate) struct OverviewPopover {
    opened: usize,
}

impl Shell {
    fn has_overview_tab(&self) -> bool {
        self.side.tabs.has_split_key(&Key::Overview)
    }

    pub(in crate::panel) fn is_overview_popover_open(&self) -> bool {
        matches!(self.over, Some(Overlay::Overview(_)))
    }

    fn can_dock_overview(&self, window: &Window) -> bool {
        self.can_dock_overview_beside(self.is_right_pane_visible(window), window)
    }

    fn can_dock_overview_beside(&self, has_split: bool, window: &Window) -> bool {
        let needed = match has_split {
            true => ROOM_TO_DOCK_BESIDE_A_SPLIT,
            false => ROOM_TO_DOCK,
        };
        matches!(self.at, At::Thread(_))
            && !self.is_split_expanded()
            && !self.has_overview_tab()
            && self.undocked_widths(window).beside_sidebar() >= needed
    }

    pub(crate) fn is_overview_docked(&self, window: &Window) -> bool {
        !self.kept.overview_hidden
            && !self.shows_trouble
            && !self.is_overview_popover_open()
            && self.can_dock_overview(window)
    }

    pub(crate) fn is_overview_docked_beside_a_split(&self, window: &Window) -> bool {
        self.is_overview_docked(window) && self.can_dock_overview_beside(true, window)
    }

    fn is_overview_shown(&self, window: &Window) -> bool {
        self.is_overview_popover_open()
            || self.is_overview_docked(window)
            || self.shown_split_key(window) == Some(&Key::Overview)
    }

    pub(crate) fn is_overview_open(&self) -> bool {
        matches!(self.at, At::Thread(_)) && self.side.shows_overview
    }

    pub(crate) fn sync_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_shown = self.is_overview_shown(window);
        if self.side.shows_overview == is_shown {
            return;
        }
        self.side.shows_overview = is_shown;
        if !is_shown {
            self.side.subthreads = AllSubthreads::default();
        }
        self.follow_panels(window, cx);
        self.follow_usage(cx);
        self.follow_space_documents(cx);
        cx.notify();
    }

    fn set_overview_hidden(&mut self, hidden: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx, |kept| kept.overview_hidden = hidden);
        self.sync_overview(window, cx);
    }

    pub(crate) fn show_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.thread.is_none() || self.is_overview_shown(window) {
            return;
        }
        if self.has_overview_tab() {
            self.select_split_tab(&Key::Overview, window, cx);
        } else if self.can_dock_overview(window) {
            self.set_overview_hidden(false, window, cx);
        } else {
            self.open_overview_popover(window, cx);
        }
    }

    pub(crate) fn toggle_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hide_overview(window, cx) {
            self.show_overview(window, cx);
        }
    }

    pub(in crate::panel) fn hide_overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_overview_shown(window) {
            return false;
        }
        if self.is_overview_popover_open() {
            self.dismiss(window, cx);
        } else if self.has_overview_tab() {
            self.close_split_tab(&Key::Overview, window, cx);
        } else {
            self.set_overview_hidden(true, window, cx);
        }
        true
    }

    fn open_overview_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.make_way(window, cx);
        self.list_focus.focus(window, cx);
        self.over = Some(Overlay::Overview(OverviewPopover {
            opened: self.next_opened(),
        }));
        self.sync_overview(window, cx);
        cx.notify();
    }

    pub(crate) fn close_overview_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_overview_popover_open() {
            self.leave_over(window, cx);
            self.sync_overview(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn render_overview_button(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let is_shown = self.is_overview_shown(window);
        let has_news = !is_shown && self.has_unopened_news(cx);
        let says = match has_news {
            true => "Overview, new",
            false => "Overview",
        };
        ui::icon_button(BUTTON, "layout-grid", says, &self.holes, cx)
            .occlude()
            .relative()
            .when(is_shown, |button| button.bg(look.pick))
            .when(has_news, |button| {
                button.child(
                    ui::dot(look.news)
                        .size(px(6.))
                        .absolute()
                        .top(px(4.))
                        .right(px(4.)),
                )
            })
            .child(self.spots.record(BUTTON.into()))
            .on_click(cx.listener(|shell, _, window, cx| shell.toggle_overview(window, cx)))
            .into_any_element()
    }

    pub(crate) fn render_docked_overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_overview_docked(window) {
            return None;
        }
        Some(
            div()
                .flex_none()
                .w(px(DOCKED_WIDTH))
                .h_full()
                .overflow_hidden()
                .child(self.render_overview(window, cx))
                .into_any_element(),
        )
    }

    pub(crate) fn render_overview_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(Overlay::Overview(popover)) = &self.over else {
            return None;
        };
        let opened = popover.opened;
        let tallest = window.viewport_size().height * MOST_OF_THE_WINDOW;
        let content = if self.side.subthreads.open {
            div()
                .h(tallest)
                .child(self.render_all_subthreads(window, cx))
                .into_any_element()
        } else {
            let OverviewParts { items, footer } = self.overview_parts(window, cx);
            div()
                .id("overview-body")
                .flex()
                .flex_col()
                .max_h(tallest)
                .overflow_y_scroll()
                .track_scroll(&self.side.overview_scroll)
                .child(overview_body(items).flex_none().pt(px(6.)).pb(px(AROUND)))
                .children(render_footer(footer, cx))
                .into_any_element()
        };
        let as_tab = ui::icon_button(
            "overview-as-tab",
            "columns-2",
            "Open as a tab",
            &self.holes,
            cx,
        )
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.open_split_tab(Tab::overview(), SplitOpen::Pinned, window, cx);
        }));
        let why_old = self
            .side_why_old()
            .map(|why| ui::why_old(why, &self.holes, cx));
        let box_ = ui::popup(cx)
            .id("overview")
            .key_context("Dialog")
            .role(Role::Dialog)
            .named("Overview")
            .focus_trap("overview", &self.list_focus)
            .w(POPOVER_WIDTH)
            .p(px(0.))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(40.))
                    .pl(px(AROUND))
                    .pr(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Overview"),
                    )
                    .children(why_old)
                    .child(as_tab),
            )
            .child(content)
            .on_mouse_down_out(cx.listener(|shell, event: &MouseDownEvent, window, cx| {
                if !shell.spots.has(BUTTON, event.position) {
                    shell.dismiss(window, cx);
                }
            }));
        let box_ = ui::float(box_, ("overview", opened), &self.holes, cx);
        let button = self.spots.of(BUTTON);
        let popover = anchored()
            .anchor(Anchor::TopRight)
            .position(point(button.right(), button.bottom() + px(4.)))
            .snap_to_window_with_margin(px(8.))
            .child(box_);
        Some(deferred(popover).with_priority(10).into_any_element())
    }
}
