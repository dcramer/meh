use super::*;
use crate::{hub::Status, update_ring, updates::Standing};
use meh_client::{
    sidebar::Page,
    underway::{self, Mark, Row, What},
};
use std::time::Instant;

const RING: Pixels = px(9.);

impl Shell {
    pub(super) fn underway(&self, cx: &App) -> Vec<Row> {
        let hub = self.hub.read(cx);
        let is_current = match hub.status {
            Status::Online => true,
            Status::Offline(_) => hub.is_gateway_updating(),
            _ => false,
        };
        let app_updates = matches!(hub.updates.standing, Standing::Getting(_));
        underway::rows(is_current.then_some(&hub.index), app_updates)
    }

    pub(super) fn render_underway(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.underway(cx).into_iter();
        let rows: Vec<_> = rows.map(|row| self.render_update(&row, cx)).collect();
        (!rows.is_empty()).then(|| {
            div()
                .id("underway")
                .role(Role::Group)
                .named("Updates")
                .flex()
                .flex_none()
                .flex_col()
                .mb(px(6.))
                .children(rows)
                .into_any_element()
        })
    }

    fn render_update(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let key = row.what.to_string();
        let trials = &self.hub.read(cx).updates.trials;
        let (proven, leads_to) = match row.what {
            What::Device(device) => (trials.share(device, Instant::now()), Page::Devices),
            What::Agent(_) => (0., Page::Profiles),
            What::Extension(_) => (0., Page::Extensions),
            What::Skills(_) => (0., Page::Skills),
            What::App => (0., Page::Devices),
        };
        let beside = row.beside();
        let ring = update_ring::draw(row.shows, proven, format!("bell-ring-{key}"), cx);
        div()
            .id(SharedString::from(format!("underway-{key}")))
            .role(Role::Button)
            .named(row.aloud())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(ROW)
            .px(px(10.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(look.quiet)
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(ring)
            .child(div().flex_1().min_w_0().truncate().child(row.words.clone()))
            .children(beside.map(|beside| div().flex_none().text_size(px(12.)).child(beside)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.over = None;
                shell.go(At::Settings(leads_to), window, cx);
                cx.notify();
            }))
    }
}

pub(super) fn ring(mark: Mark, look: &crate::look::Look) -> AnyElement {
    let icon = ui::icon("updating").size(RING);
    match mark {
        Mark::Turning => ui::turning(icon, look.text),
        Mark::Waiting => icon.text_color(look.quiet).into_any_element(),
    }
}
