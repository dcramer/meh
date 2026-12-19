use crate::{
    look::look,
    rows::{Row, panel, section_with},
    shell::{At, Shell},
    ui::{self, busy},
};
use gpui_kit::*;
use meh_client::{
    usage::{self, Day, Used},
    words,
};
use meh_proto::id::ProfileId;

pub const DAYS: u64 = 14;
const TALLEST: f32 = 56.;

impl Shell {
    pub fn used(&self, id: ProfileId, cx: &App) -> Option<Used> {
        let hub = self.hub.read(cx);
        let kept = &hub.usage.known()?.used;
        let now = meh_client::now_ms();
        Some(usage::used(&hub.index, kept, id, DAYS, now))
    }

    pub fn render_used(&self, id: ProfileId, cx: &mut Context<Self>) -> AnyElement {
        let title = format!("Last {DAYS} days");
        let Some(used) = self.used(id, cx) else {
            let row = panel(cx).min_h(px(52.)).id("used");
            let usage = &self.hub.read(cx).usage;
            let row = match usage.problem() {
                _ if usage.is_asked() => row.child(busy("Asking your gateway", cx)),
                Some(why) => row.child(ui::quiet(why.to_owned(), cx)),
                None => row.child(ui::quiet("Your gateway keeps these numbers.", cx)),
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
        let counted = hub.usage.known().map(|kept| &kept.devices);
        let is_counted = |worker| counted.is_some_and(|devices| devices.contains(worker));
        let workers = hub.index.workers.iter();
        let uncounted =
            workers.filter(|(worker, info)| info.profiles.contains(&id) && !is_counted(*worker));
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
