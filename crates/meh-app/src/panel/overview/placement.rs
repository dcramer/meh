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

const ROOM_TO_START_OPEN: f32 = 1160.;
const POPOVER_WIDTH: Pixels = px(340.);
const MOST_OF_THE_WINDOW: f32 = 0.7;
const BUTTON: &str = "overview-button";

pub(crate) struct OverviewPopover {
    opened: usize,
}

impl Shell {
    pub(crate) fn is_overview_tab_in_sight(&self, window: &Window) -> bool {
        let tabs = &self.side.tabs;
        let is_split_in_sight = self.is_right_pane_visible(window)
            || self.is_split_expanded()
            || self.is_narrow_workspace(window);
        tabs.has_main_key(&Key::Overview)
            || (is_split_in_sight && tabs.has_split_key(&Key::Overview))
    }

    pub(in crate::panel) fn is_overview_popover_open(&self) -> bool {
        matches!(self.over, Some(Overlay::Overview(_)))
    }

    fn wants_default_overview(&self, window: &Window) -> bool {
        matches!(self.at, At::Thread(_))
            && self.side.thread.is_some()
            && !self.kept.overview_hidden
            && self.widths(window).beside_sidebar() >= ROOM_TO_START_OPEN
    }

    fn is_overview_shown(&self, window: &Window) -> bool {
        self.is_overview_popover_open() || self.shown_keys(window).contains(&&Key::Overview)
    }

    pub(crate) fn is_overview_open(&self) -> bool {
        matches!(self.at, At::Thread(_)) && self.side.shows_overview
    }

    pub(crate) fn sync_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_wanted = self.wants_default_overview(window);
        if self.side.tabs.sync_default_overview(is_wanted) {
            cx.notify();
        }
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

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn show_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.thread.is_none() || self.is_overview_shown(window) {
            return;
        }
        if self.is_overview_tab_in_sight(window) {
            self.select_tab(&Key::Overview, window, cx);
        } else {
            self.open_overview_popover(window, cx);
        }
    }

    fn toggle_overview_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.is_overview_popover_open() {
            true => self.dismiss(window, cx),
            false => self.open_overview_popover(window, cx),
        }
    }

    fn keep_overview_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx, |kept| kept.overview_hidden = false);
        self.open_split_tab(Tab::overview(), SplitOpen::Pinned, window, cx);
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

    pub(crate) fn render_overview_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let is_shown = self.is_overview_popover_open();
        let has_news = !is_shown && self.has_unopened_news(cx);
        let says = match has_news {
            true => "Overview, new",
            false => "Overview",
        };
        let button = ui::icon_button(BUTTON, "layout-grid", says, &self.holes, cx)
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
            .on_click(
                cx.listener(|shell, _, window, cx| shell.toggle_overview_popover(window, cx)),
            );
        button.into_any_element()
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
        let keep_open = ui::icon_button(
            "keep-overview-open",
            "panel-right",
            "Keep open",
            &self.holes,
            cx,
        )
        .on_click(cx.listener(|shell, _, window, cx| shell.keep_overview_open(window, cx)));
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
                    .child(keep_open),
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
