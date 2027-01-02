use super::{
    AROUND_WORDS, ICON_TILE, LINE, SidebarEvent, SidebarView,
    content::{Footer, Inbox},
    line,
};
use crate::{
    notifications::active_updates,
    shell::{At, ConnectionStatus},
    theme::look,
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{formatting, icons, sidebar::Page};
use meh_proto::thread::State;

const SETTINGS: At = At::Settings(Page::General);

impl SidebarView {
    pub(super) fn render_footer(
        &self,
        footer: &Footer,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_settings_open = footer.is_settings_open;
        let has_devices = footer.devices > 0;
        let left = if has_devices {
            let label = formatting::count(footer.devices as u64, "device");
            line("devices", "activity", label, "", footer.is_devices_open, cx)
                .relative()
                .child(self.spots.record("devices".into()))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleDevices)))
        } else {
            line(
                "settings",
                icons::SETTINGS,
                "Settings",
                "",
                is_settings_open,
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Go(SETTINGS))))
        };
        let settings = has_devices.then(|| {
            self.render_icon(
                "settings",
                icons::SETTINGS,
                "Settings",
                is_settings_open,
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Go(SETTINGS))))
        });
        let activity = self
            .render_icon(
                "activity",
                icons::ACTIVITY,
                "Activity",
                footer.is_activity_open,
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ShowActivity)));
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(8.))
            .pr(px(10.))
            .child(left.flex_1().min_w_0())
            .children(settings)
            .child(activity)
            .child(self.render_inbox(&footer.inbox, cx))
    }

    fn render_icon(
        &self,
        id: &'static str,
        icon: &'static str,
        name: &'static str,
        is_open: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let look = look(cx);
        let color = if is_open { look.text } else { look.quiet };
        let icon = ui::icon(icon).text_color(color);
        ui::icon_button_with(icon, id, name, &self.holes, cx)
            .when(is_open, |button| button.bg(look.pick))
    }

    fn render_inbox(&self, inbox: &Inbox, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        let says = match inbox.news {
            Some(State::NeedsYou) => "Inbox, needs you",
            Some(_) => "Inbox, new",
            None if inbox.updating.is_some() => "Inbox, updating",
            None => "Inbox",
        };
        let (mark, edge) = match inbox.news {
            Some(state) => (Some(ui::mark(state, false, &look, cx)), 3.),
            None => {
                let ring = inbox.updating.map(|mark| active_updates::ring(mark, &look));
                (ring, 1.)
            }
        };
        let around_mark = if inbox.is_open { look.pick } else { look.rail };
        self.render_icon("bell", icons::NOTIFICATIONS, says, inbox.is_open, cx)
            .relative()
            .children(mark.map(|mark| {
                div()
                    .absolute()
                    .top(px(edge))
                    .right(px(edge))
                    .p(px(1.5))
                    .rounded_full()
                    .bg(around_mark)
                    .child(mark)
            }))
            .child(self.spots.record("bell".into()))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleInbox)))
    }
}

pub(super) fn connection_line(
    status: &ConnectionStatus,
    shows_trouble: bool,
    cx: &mut Context<SidebarView>,
) -> AnyElement {
    let right = status.unsent.as_ref().or(status.since.as_ref()).cloned();
    let look = look(cx);
    let icon_color = if status.is_warning {
        look.needs_you
    } else {
        look.failed
    };
    let words = SharedString::from(status.words.clone());
    let line = ui::selectable_row(div().id("trouble"), words.clone(), shows_trouble, &look)
        .text_color(look.text)
        .flex()
        .items_center()
        .gap(px(9.))
        .h(LINE)
        .px(AROUND_WORDS)
        .rounded(ui::corner::CONTROL)
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_none()
                .size(ICON_TILE)
                .child(ui::icon(status.icon).text_color(icon_color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(look.text)
                .child(words),
        )
        .when_some(right, |it, right| {
            it.child(
                div()
                    .flex_none()
                    .text_size(ui::text::NOTE)
                    .text_color(look.faint)
                    .font_features(ui::even_digits())
                    .child(right),
            )
        })
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ShowTrouble)));
    div().px(px(8.)).pt(px(6.)).child(line).into_any_element()
}
