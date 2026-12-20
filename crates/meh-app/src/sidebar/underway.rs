use super::LINE;
use crate::{
    hub::Status,
    leaving::Leaving,
    look::look,
    motion,
    names::Named as _,
    over::Over,
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _},
    update_ring,
    updates::Standing,
};
use gpui_kit::*;
use meh_client::{
    devices::Shows,
    sidebar::Page,
    underway::{self, Line, Row},
};
use meh_link::api::updates::Of;
use std::time::Instant;

const TALLEST: Pixels = px(320.);
const SPOT: &str = "underway";

impl Shell {
    fn app_underway(&self, cx: &App) -> Option<Shows> {
        match self.hub.read(cx).updates.standing {
            Standing::Getting(_) => Some(Shows::Restarting),
            Standing::Ready(_) => Some(Shows::Ready),
            _ => None,
        }
    }

    fn underway(&self, cx: &App) -> Vec<Row> {
        let hub = self.hub.read(cx);
        if matches!(hub.status, Status::Offline(_)) && !hub.is_gateway_updating() {
            return vec![];
        }
        underway::rows(&hub.index, |id| self.extension_name(id, cx))
    }

    fn update_mark(
        &self,
        shows: Option<Shows>,
        of: Option<&Of>,
        id: SharedString,
        cx: &App,
    ) -> AnyElement {
        let proven = match of {
            Some(Of::Device { device }) => {
                let trials = &self.hub.read(cx).updates.trials;
                trials.share(*device, Instant::now())
            }
            _ => 0.,
        };
        match shows {
            Some(shows) => update_ring::draw(shows, proven, id, cx),
            None => ui::icon("triangle-alert")
                .text_color(look(cx).failed)
                .into_any_element(),
        }
    }

    pub(super) fn render_underway(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.underway(cx);
        let Line {
            shows,
            words,
            beside,
        } = underway::line(&rows, self.app_underway(cx))?;
        let only = rows.first().filter(|_| rows.len() == 1).map(|row| &row.of);
        let mark = self.update_mark(shows, only, "underway-all".into(), cx);
        let look = look(cx);
        let is_open = matches!(self.over, Some(Over::Underway { .. }));
        let line = row("underway", mark, words, &beside, beside.clone(), cx)
            .relative()
            .bg(if is_open { look.pick } else { look.hover })
            .hover(|style| style.bg(look.pick))
            .child(self.spots.record_borderless(SPOT.into()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if shows == Some(Shows::Ready) {
                    shell.restart_app(cx);
                } else {
                    shell.show_underway(window, cx);
                }
            }));
        let line = div()
            .relative()
            .flex_none()
            .px(px(8.))
            .pt(px(6.))
            .child(line);
        Some(motion::arrive(line, "underway-came", motion::USUAL, cx))
    }

    fn restart_app(&self, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.leave(Leaving::RestartToUpdate, cx);
        });
    }

    fn show_underway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.over, Some(Over::Underway { .. })) {
            return self.dismiss(window, cx);
        }
        self.let_go_of_page(cx);
        self.list_focus.focus(window, cx);
        let opened = self.next_opened();
        self.over = Some(Over::Underway { opened });
        cx.notify();
    }

    pub fn close_underway_if_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = underway::line(&self.underway(cx), self.app_underway(cx));
        let has_details = line.is_some_and(|line| line.shows != Some(Shows::Ready));
        if matches!(self.over, Some(Over::Underway { .. })) && !has_details {
            self.dismiss(window, cx);
        }
    }

    fn render_app_row(&self, shows: Shows, cx: &mut Context<Self>) -> Stateful<Div> {
        let is_ready = shows == Shows::Ready;
        let name = match is_ready {
            true => "Restart to update",
            false => "This app",
        };
        let mark = self.update_mark(Some(shows), None, "underway-app".into(), cx);
        self.render_update("underway-app".into(), mark, name.into(), Some(shows), cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.over = None;
                if is_ready {
                    shell.focus_main(window, cx);
                    shell.restart_app(cx);
                } else {
                    shell.go(At::Settings(Page::Devices), window, cx);
                }
                cx.notify();
            }))
    }

    fn render_update(
        &self,
        id: SharedString,
        mark: AnyElement,
        name: String,
        shows: Option<Shows>,
        cx: &App,
    ) -> Stateful<Div> {
        let (beside, says) = (underway::percent(shows), underway::aloud(shows));
        row(id, mark, name, &says, beside, cx).lit(None, look(cx).raise_2)
    }

    fn render_underway_row(&self, its: Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = SharedString::from(format!("underway-{:?}", its.of));
        let mark = self.update_mark(its.shows, Some(&its.of), id.clone(), cx);
        let page = its.page;
        let row = self
            .render_update(id, mark, its.name, its.shows, cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.over = None;
                shell.go(At::Settings(page), window, cx);
                cx.notify();
            }));
        match its.why {
            Some(why) => row.tooltip(ui::tip_in_list(why, &self.holes)),
            None => row,
        }
    }

    pub fn render_underway_card(
        &self,
        opened: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = self.app_underway(cx);
        let app = app.map(|shows| self.render_app_row(shows, cx));
        let rows = self.underway(cx).into_iter();
        let rows: Vec<_> = rows.map(|row| self.render_underway_row(row, cx)).collect();
        let rows = div()
            .id("underway-rows")
            .flex()
            .flex_col()
            .max_h(TALLEST.min(window.viewport_size().height * 0.7))
            .overflow_y_scroll()
            .children(app)
            .children(rows);
        let card = ui::popup(cx)
            .id("underway-card")
            .key_context("List")
            .track_focus(&self.list_focus)
            .role(Role::Dialog)
            .named("Updates")
            .w(self.spots.width_of(SPOT))
            .child(rows)
            .on_mouse_down_out(cx.listener(|shell, event: &MouseDownEvent, window, cx| {
                if !shell.spots.is_on(SPOT, event.position) {
                    shell.dismiss(window, cx);
                }
            }));
        let card = ui::float(card, ("underway-card", opened), &self.holes, cx);
        anchored()
            .anchor(Anchor::BottomLeft)
            .position(self.spots.over_first(&[SPOT]))
            .snap_to_window_with_margin(px(8.))
            .child(card)
            .into_any_element()
    }
}

fn row(
    id: impl Into<ElementId>,
    mark: AnyElement,
    name: String,
    says: &str,
    beside: String,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let aloud = match says.is_empty() {
        true => name.clone(),
        false => format!("{name}, {says}"),
    };
    div()
        .id(id)
        .role(Role::Button)
        .named(aloud)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(LINE)
        .px(px(7.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_color(look.quiet)
        .ring(look.focus)
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(
            div()
                .flex_none()
                .text_color(look.faint)
                .text_size(px(12.))
                .child(beside),
        )
}
