use crate::{shell::Shell, tab_drag::DragFrom, theme::look, ui};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::tabs::{Key, is_same_key};
use meh_proto::pr::{PULL_REQUEST_PANEL, display::Tone};

impl Shell {
    pub(super) fn render_panel_header(
        &self,
        card_action: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let at_home = self.side.tabs.at.is_none() && !self.side.subthreads.open;
        let why_old = self
            .side_why_old(cx)
            .map(|why| ui::why_old(why, &self.holes, cx).pl(px(6.)));
        if at_home {
            return div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(ui::CONTROL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(look.text)
                        .child("Overview"),
                )
                .children(why_old)
                .into_any_element();
        }
        let open = self.side.tabs.at.as_ref();
        let has_news = self
            .side_news(cx)
            .iter()
            .any(|tab| !open.is_some_and(|at| is_same_key(at, &tab.key)));
        let back = ui::icon_button("overview", "chevron-left", "Overview", &self.holes, cx)
            .occlude()
            .relative()
            .when(has_news, |back| {
                back.child(
                    ui::dot(look.news)
                        .size(px(7.))
                        .absolute()
                        .top(px(3.))
                        .right(px(2.)),
                )
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.open_overview(window, cx)));
        let (icon, title, drag) = if self.side.subthreads.open {
            let icon = ui::icon("network").size(px(14.)).text_color(look.quiet);
            (Some(icon), "Subthreads".to_owned(), None)
        } else if let Some(tab) = self.side.tabs.current() {
            let pr = self.pull_request_in(&tab.key, cx);
            let called = self.tab_title(tab);
            let icon = match pr {
                Some((icon, tone)) => ui::pr(icon, tone, &look).size(px(14.)),
                None => ui::icon(&tab.icon).size(px(14.)).text_color(look.quiet),
            };
            let drag = self.make_dragged_tab(
                tab.clone(),
                DragFrom::SideHeader,
                None,
                Some(called.clone()),
                window,
                cx,
            );
            (Some(icon), called, drag)
        } else {
            (None, String::new(), None)
        };
        let to_tab = (!self.side.subthreads.open).then(|| {
            ui::icon_button(
                "open-in-tab",
                "panel-top",
                "Open in new tab",
                &self.holes,
                cx,
            )
            .occlude()
            .on_click(cx.listener(|shell, _, window, cx| shell.move_side_to_tab(window, cx)))
        });
        let handle = div()
            .id("panel-drag")
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(4.))
            .when(drag.is_some(), |el| el.cursor_grab())
            .children(icon.map(|icon| {
                div()
                    .w(px(16.))
                    .flex()
                    .flex_none()
                    .justify_center()
                    .mr(px(4.))
                    .child(icon)
            }))
            .child(
                div()
                    .id("panel-title")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::CONTROL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look.text)
                    .tooltip(ui::tip(title.clone(), &self.holes))
                    .child(title),
            )
            .when_some(drag, |el, drag| {
                el.on_drag(drag, self.tab_drag_constructor(cx))
            });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(4.))
            .when(self.is_dragging_side_header(cx), |el| el.opacity(0.45))
            .child(back)
            .child(handle)
            .children(why_old)
            .children(card_action)
            .children(to_tab)
            .into_any_element()
    }

    pub(crate) fn tab_title(&self, tab: &meh_client::tabs::Tab) -> String {
        match &tab.key {
            Key::Tool(id) => self
                .side
                .plugin(id)
                .map_or(tab.name.clone(), |plugin| plugin.name.clone()),
            _ => tab.name.clone(),
        }
    }

    pub(crate) fn pull_request_in(&self, key: &Key, cx: &App) -> Option<(&'static str, Tone)> {
        self.pull_request_of(self.side.thread?, key, cx)
    }

    pub(crate) fn pull_request_of(
        &self,
        owner: meh_proto::id::ThreadId,
        key: &Key,
        cx: &App,
    ) -> Option<(&'static str, Tone)> {
        let all = self.pull_requests(owner, cx)?;
        match key {
            Key::Tool(id) if id == PULL_REQUEST_PANEL => Some((all.icon, all.tone)),
            _ => None,
        }
    }
}
