use crate::{shell::Shell, theme::look, ui};
use gpui_kit::*;
use meh_client::tabs::Key;
use meh_proto::pr::{PULL_REQUEST_PANEL, display::Tone};

impl Shell {
    pub(super) fn render_panel_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let why_old = self
            .side_why_old()
            .map(|why| ui::why_old(why, &self.holes, cx).pl(px(6.)));
        let close = ui::icon_button("close-overview", "x", "Hide right pane", &self.holes, cx)
            .size(px(26.))
            .occlude()
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.close_right_pane(window, cx);
            }));
        if !self.side.subthreads.open {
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
                        .text_size(ui::text::CONTROL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(look.text)
                        .child("Overview"),
                )
                .children(why_old)
                .child(self.render_add_panel(cx))
                .child(close)
                .into_any_element();
        }
        let back = ui::icon_button("overview", "chevron-left", "Overview", &self.holes, cx)
            .occlude()
            .on_click(cx.listener(|shell, _, window, cx| shell.open_overview(window, cx)));
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(4.))
            .child(back)
            .child(
                div()
                    .w(px(16.))
                    .flex()
                    .flex_none()
                    .justify_center()
                    .mr(px(4.))
                    .child(ui::icon("network").size(px(14.)).text_color(look.quiet)),
            )
            .child(
                div()
                    .id("panel-title")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::text::CONTROL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look.text)
                    .child("Subthreads"),
            )
            .child(close)
            .into_any_element()
    }

    pub(crate) fn tab_title(&self, tab: &meh_client::tabs::Tab, cx: &App) -> String {
        match &tab.key {
            Key::Tool(id) => self
                .side
                .plugin(id)
                .map_or(tab.name.clone(), |plugin| plugin.name.clone()),
            Key::Artifact(id) => self
                .hub
                .read(cx)
                .index
                .artifacts
                .get(id)
                .map_or_else(|| tab.name.clone(), |summary| summary.name.clone()),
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
