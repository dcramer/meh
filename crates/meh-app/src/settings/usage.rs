use crate::{
    look::look,
    motion,
    rows::{Row, panel, section_with},
    shell::{At, Shell},
    ui::{self, busy},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    limits::Window as Limit,
    usage::{self, Day, Used},
    words,
};
use meh_link::api::for_worker;
use meh_proto::id::ProfileId;

pub const DAYS: u64 = 14;
const LOW: f64 = 25.;
const TALLEST: f32 = 56.;
const WIDEST: f32 = 748.;
const SIDES: f32 = 24.;

impl Shell {
    pub fn ask_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let since_ms =
            words::start_of_day(meh_client::now_ms()).saturating_sub((DAYS - 1) * words::DAY_MS);
        let workers = self.hub.read(cx).index.workers.iter();
        let online: Vec<_> = workers
            .filter(|(_, info)| info.online)
            .map(|(id, _)| *id)
            .collect();
        self.fields
            .usage
            .retain(|worker, _| online.contains(worker));
        self.fields.usage_waiting = online.len();
        for worker in online {
            let asked = link.ask_worker(worker, for_worker::Usage { since_ms });
            self.ask_either(asked, window, cx, move |shell, report, _, cx| {
                shell.fields.usage_waiting = shell.fields.usage_waiting.saturating_sub(1);
                shell.fields.usage_known |= shell.fields.usage_waiting == 0;
                if let Ok(report) = report {
                    shell.fields.usage.insert(worker, report);
                }
                cx.notify();
            });
        }
    }

    pub fn used(&self, id: ProfileId, cx: &App) -> Option<Used> {
        let is_known = self.fields.usage_known && !self.fields.usage.is_empty();
        is_known.then(|| {
            let turns = self.fields.usage.values().flat_map(|report| &report.turns);
            let index = &self.hub.read(cx).index;
            usage::used(index, turns, id, DAYS, meh_client::now_ms())
        })
    }

    pub fn render_used(&self, id: ProfileId, cx: &mut Context<Self>) -> AnyElement {
        let title = format!("Last {DAYS} days");
        let Some(used) = self.used(id, cx) else {
            let row = panel(cx).min_h(px(52.)).id("used");
            let row = if self.fields.usage_waiting > 0 {
                row.child(busy("Asking your devices", cx))
            } else {
                let words = "Your devices keep these numbers, and none of them are online.";
                row.child(ui::quiet(words, cx))
            };
            return section_with(title, div(), [row]);
        };
        if used.tokens == 0 {
            let start = ui::button("new-with", "New thread", ui::Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.new_thread_with(id, window, cx)),
            );
            let row = panel(cx).min_h(px(52.)).justify_between();
            let row = row.child(ui::quiet("Nothing used", cx)).child(start);
            return section_with(title, div(), [row.id("used")]);
        }
        let tokens = format!("{} tokens", words::tokens(used.tokens));
        let mut all = match &used.billed {
            Some(cost) => format!("{cost}, {tokens}"),
            None => tokens,
        };
        let hub = self.hub.read(cx);
        let uncounted = hub.index.workers.iter().filter(|(worker, info)| {
            info.profiles.contains(&id) && !self.fields.usage.contains_key(worker)
        });
        let uncounted: Vec<_> = uncounted.map(|(it, _)| hub.device_name(*it)).collect();
        if !uncounted.is_empty() {
            all = format!("{all}, without {}", words::all(&uncounted));
        }
        let chart = panel(cx).p(px(16.)).id("used");
        let chart = chart.child(self.render_days(&used.days, cx));
        let threads = used.heaviest.into_iter().enumerate().map(|(at, heavy)| {
            let to = At::Thread(heavy.thread);
            Row::new(heavy.title)
                .detail(heavy.project)
                .state(words::tokens(heavy.tokens), cx)
                .opens(
                    ("heavy", at),
                    cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)),
                )
                .plain()
                .render(cx)
        });
        let rows: Vec<_> = std::iter::once(chart).chain(threads).collect();
        section_with(title, ui::quiet(all, cx), rows)
    }

    fn render_days(&self, days: &[Day], cx: &App) -> AnyElement {
        let look = look(cx);
        let most = days.iter().map(|day| day.tokens).max().unwrap_or_default();
        let peak = days.iter().position(|day| day.tokens == most);
        let columns = days.iter().enumerate().map(|(at, day)| {
            let share = day.tokens as f32 / most.max(1) as f32;
            let tokens = words::tokens(day.tokens);
            let label = (peak == Some(at)).then(|| {
                ui::quiet(tokens.clone(), cx)
                    .text_size(px(12.))
                    .whitespace_nowrap()
            });
            div()
                .id(("day", at))
                .group("day")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .gap(px(2.))
                .tooltip(ui::tip(format!("{tokens} on {}", day.name), &self.holes))
                .children(label)
                .child(
                    div()
                        .w_full()
                        .max_w(px(24.))
                        .h(px((share * TALLEST).max(2.)))
                        .rounded_t(px(if share * TALLEST >= 4. { 4. } else { 1. }))
                        .bg(look.bar)
                        .group_hover("day", |bar| bar.bg(look.text)),
                )
        });
        let ends = [days.first(), days.last()].map(|day| {
            let name = day.map(|day| day.name.clone()).unwrap_or_default();
            ui::quiet(name, cx).text_size(px(12.))
        });
        let told: Vec<_> = days
            .iter()
            .map(|day| format!("{} on {}", words::tokens(day.tokens), day.name))
            .collect();
        div()
            .id("days")
            .role(Role::Image)
            .aria_label(format!("Tokens per day: {}", told.join(", ")))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .h(px(76.))
                    .flex()
                    .items_end()
                    .gap(px(4.))
                    .children(columns),
            )
            .child(div().flex().justify_between().children(ends))
            .into_any_element()
    }
}

pub fn meters(id: ProfileId, limits: Vec<Limit>, cx: &App) -> AnyElement {
    const NARROWEST: f32 = 170.;
    let meters = limits.into_iter().map(|limit| {
        let look = look(cx);
        let left = limit.left.map(|left| format!("{left:.0}% left"));
        let share = limit.left.unwrap_or_default();
        let level = if share < LOW { look.text } else { look.quiet };
        let label = format!(
            "{}: {}",
            limit.name,
            left.as_deref().unwrap_or(&limit.resets)
        );
        let words = div()
            .flex()
            .justify_between()
            .gap(px(8.))
            .child(ui::quiet(limit.name.clone(), cx).min_w_0().truncate())
            .children(left.map(|left| {
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(left)
            }));
        let bar = limit.left.map(|_| bar((share / 100.) as f32, level, cx));
        div()
            .id(SharedString::from(format!("{id}-{}", limit.name)))
            .role(Role::Meter)
            .aria_label(label)
            .flex_1()
            .min_w(px(NARROWEST))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(13.))
            .child(words)
            .children(bar)
            .when(!limit.resets.is_empty(), |meter| {
                meter.child(ui::quiet(limit.resets.clone(), cx))
            })
    });
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_x(px(24.))
        .gap_y(px(12.))
        .children(meters)
        .into_any_element()
}

pub fn bar(share: f32, level: Rgba, cx: &App) -> Div {
    let level = motion::follow(
        div().h_full().rounded_full().bg(level),
        "level",
        share.clamp(0., 1.),
        |level, share| level.w(relative(share)),
        cx,
    );
    let track = div().h(px(6.)).rounded_full().overflow_hidden();
    track.bg(look(cx).raise_3).child(level)
}

impl Shell {
    pub fn room_on_a_page(&self, window: &Window) -> f32 {
        self.room_beside(window).min(WIDEST) - SIDES * 2.
    }
}

pub fn page(
    name: impl Into<SharedString>,
    gap: Pixels,
    content: Vec<AnyElement>,
    scroll: &ScrollHandle,
) -> AnyElement {
    div()
        .id(name.into())
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .vertical_scrollbar(scroll)
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .flex_none()
                .w_full()
                .max_w(px(WIDEST))
                .px(px(SIDES))
                .pt(px(28.))
                .pb(px(48.))
                .flex()
                .flex_col()
                .gap(gap)
                .children(content),
        )
        .into_any_element()
}
