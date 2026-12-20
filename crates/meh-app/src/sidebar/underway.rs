use super::LINE;
use crate::{
    hub::Status,
    leaving::Leaving,
    look::look,
    motion,
    names::Named as _,
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _},
    update_ring,
    updates::Standing,
};
use gpui_kit::*;
use meh_client::{
    devices::Shows,
    sidebar::Page,
    underway::{self, Row},
};
use meh_link::api::updates::Of;
use std::time::Instant;

const MOST: f32 = 5.5;

impl Shell {
    fn own_update(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (shows, name, word) = match self.hub.read(cx).updates.standing {
            Standing::Getting(_) => (Shows::Restarting, "This app", "Updating"),
            Standing::Ready(_) => (Shows::Ready, "Restart to update", ""),
            _ => return None,
        };
        let ring = update_ring::draw(shows, 0., "underway-app", cx);
        let row = row("underway-app".into(), ring, name.into(), word.into(), cx);
        Some(row.on_click(cx.listener(move |shell, _, window, cx| {
            if shows == Shows::Ready {
                shell.hub.update(cx, |hub, cx| {
                    hub.leave(Leaving::RestartToUpdate, cx);
                });
            } else {
                shell.go(At::Settings(Page::Devices), window, cx);
            }
        })))
    }

    fn underway(&self, cx: &App) -> Vec<Row> {
        let hub = self.hub.read(cx);
        if matches!(hub.status, Status::Offline(_)) && !hub.is_gateway_updating() {
            return vec![];
        }
        let mut rows = underway::rows(&hub.index, |id| self.extension_name(id, cx));
        rows.retain(|row| self.at.page() != Some(row.page));
        rows
    }

    fn underway_row(&self, its: Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = SharedString::from(format!("underway-{:?}", its.of));
        let proven = match its.of {
            Of::Device { device } => {
                let trials = &self.hub.read(cx).updates.trials;
                trials.share(device, Instant::now())
            }
            _ => 0.,
        };
        let mark = match its.shows {
            Some(shows) => update_ring::draw(shows, proven, id.clone(), cx),
            None => ui::icon("triangle-alert")
                .text_color(look(cx).failed)
                .into_any_element(),
        };
        let page = its.page;
        let row = row(id, mark, its.name.into(), its.word.into(), cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.go(At::Settings(page), window, cx)),
        );
        match its.why {
            Some(why) => row.tooltip(ui::tip(why, &self.holes)),
            None => row,
        }
    }

    pub(super) fn render_underway(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let own = match self.at.page() {
            Some(Page::Devices) => None,
            _ => self.own_update(cx),
        };
        let rows = self.underway(cx).into_iter();
        let rows: Vec<_> = rows.map(|row| self.underway_row(row, cx)).collect();
        if own.is_none() && rows.is_empty() {
            return None;
        }
        let card = div()
            .id("underway")
            .flex()
            .flex_col()
            .max_h(LINE * MOST)
            .overflow_y_scroll()
            .rounded(px(8.))
            .bg(look(cx).hover)
            .children(own)
            .children(rows);
        let card = div()
            .relative()
            .flex_none()
            .px(px(8.))
            .pt(px(6.))
            .child(card);
        Some(motion::arrive(card, "underway-came", motion::USUAL, cx))
    }
}

fn row(
    id: SharedString,
    mark: AnyElement,
    name: SharedString,
    word: SharedString,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let says = match word.is_empty() {
        true => name.clone(),
        false => SharedString::from(format!("{name}, {word}")),
    };
    div()
        .id(id)
        .role(Role::Button)
        .named(says)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(LINE)
        .px(px(7.))
        .rounded(px(8.))
        .cursor_pointer()
        .text_color(look.quiet)
        .lit(None, look.pick)
        .ring(look.focus)
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(
            div()
                .flex_none()
                .text_color(look.faint)
                .text_size(px(12.))
                .child(word),
        )
}
