use super::{
    BETWEEN, SidebarEvent, SidebarView,
    content::{PinnedArtifact, PinnedPage, Threads},
    line_with_unread, show_artifact_menu_on_click,
};
use crate::{
    panel::artifact_menu::ArtifactMenuPlace,
    theme::look,
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const UNPIN: Pixels = px(22.);

impl SidebarView {
    pub(super) fn render_pins(&self, threads: &Threads, cx: &mut Context<Self>) -> Option<Div> {
        let pages = threads.pages.iter();
        let mut pinned: Vec<_> = pages.map(|its| self.render_page(its, cx)).collect();
        let artifacts = threads.artifacts.iter();
        pinned.extend(artifacts.map(|its| self.render_pinned_artifact(its, cx)));
        if pinned.is_empty() {
            return None;
        }
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(BETWEEN)
                .pt(BETWEEN)
                .rounded(ui::corner::CARD)
                .when(threads.are_pins_lit, |d| d.bg(look(cx).pick))
                .child(self.record_pin_bounds())
                .children(pinned),
        )
    }

    fn render_pinned_artifact(
        &self,
        its: &PinnedArtifact,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let artifact = its.id;
        let place = ArtifactMenuPlace::SidebarPinned;
        let group = SharedString::from(format!("artifact-{artifact}"));
        let more_id = SharedString::from(format!("pinned-artifact-more-{artifact}"));
        let more = ui::icon_button(more_id, "ellipsis", "More", &self.holes, cx)
            .size(UNPIN)
            .hide_until_focused(look(cx).focus)
            .group_hover(group.clone(), |style| style.opacity(1.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let more = show_artifact_menu_on_click(more, artifact, place, group.clone(), cx);
        let icon = ui::known_icon(its.icon.as_deref().unwrap_or("layout-grid"));
        let row = line_with_unread(
            group.clone(),
            (icon, None),
            its.name.clone(),
            "",
            its.is_open,
            Some(group.clone()),
            cx,
        )
        .relative()
        .child(self.spots.record(group.clone().into()))
        .child(div().ml_auto().mr(px(-3.)).flex_none().child(more))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(SidebarEvent::OpenPinnedArtifact(artifact));
        }));
        self.artifact_menu_and_drag(row, artifact, place, group, its.drag.clone(), cx)
    }

    fn render_page(&self, its: &PinnedPage, cx: &mut Context<Self>) -> Stateful<Div> {
        let page = &its.page;
        let (extension, page_id, place) = (page.extension, page.page, page.place);
        let key = match page_id {
            None => extension.to_string(),
            Some(page) => format!("{extension}-{page}"),
        };
        let group = SharedString::from(format!("page-{key}"));
        let id = SharedString::from(format!("unpin-{key}"));
        let says = format!("Unpin {}", page.name);
        let unpin = ui::icon_button(id, "pin-off", says, &self.holes, cx)
            .size(UNPIN)
            .hide_until_focused(look(cx).focus)
            .group_hover(group.clone(), |style| style.opacity(1.))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(SidebarEvent::UnpinPage(extension, page_id));
            }));
        line_with_unread(
            group.clone(),
            (ui::known_icon(&page.icon), page.unread),
            page.name.clone(),
            "",
            its.is_open,
            Some(group),
            cx,
        )
        .child(div().ml_auto().mr(px(-3.)).flex_none().child(unpin))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(SidebarEvent::OpenPlace(place))))
    }
}
