use super::*;
use crate::{hub::Status, update_ring, updates::Standing};
use meh_client::{
    sidebar::Page,
    underway::{self, Row, What},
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

    pub(super) fn is_updating(&self, cx: &App) -> bool {
        self.underway(cx).iter().any(Row::goes_on)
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
        let (key, proven) = match row.what {
            What::Device(device) => {
                let trials = &self.hub.read(cx).updates.trials;
                (device.to_string(), trials.share(device, Instant::now()))
            }
            What::App => ("app".to_owned(), 0.),
        };
        let percent = row.percent().map(|percent| format!("{percent}%"));
        let aloud = match &percent {
            Some(percent) => format!("{}, {percent}", row.words),
            None => row.words.clone(),
        };
        let ring = update_ring::draw(row.shows, proven, format!("bell-ring-{key}"), cx);
        div()
            .id(SharedString::from(format!("underway-{key}")))
            .role(Role::Button)
            .named(aloud)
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
            .children(percent.map(|percent| div().flex_none().text_size(px(12.)).child(percent)))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.over = None;
                shell.go(At::Settings(Page::Devices), window, cx);
                cx.notify();
            }))
    }
}

pub(super) fn ring(look: &crate::look::Look) -> AnyElement {
    ui::turning(ui::icon("updating").size(RING), look.text)
}
