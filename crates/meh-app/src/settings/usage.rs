use crate::{
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Ring as _, busy,
        rows::{Row, panel, section_with},
    },
    ui_inspector::Named as _,
};
use gpui_kit::*;
use meh_client::{
    activity::Asked,
    formatting,
    provider_keys::could_start_with,
    usage::{self, DAYS_SHOWN, Day, Used},
};
use meh_proto::id::ProfileId;

const TALLEST: f32 = 56.;

impl Shell {
    pub fn used(&self, id: ProfileId, cx: &App) -> Option<Used> {
        let kept = self.usage_kept();
        let (index, now) = (&self.hub.read(cx).index, meh_client::now_ms());
        Some(usage::used(index, kept.here()?, id, now))
    }

    pub fn render_used(&self, id: ProfileId, cx: &mut Context<Self>) -> AnyElement {
        let title = format!("Last {DAYS_SHOWN} days");
        let Some(used) = self.used(id, cx) else {
            let row = panel(cx).min_h(px(52.)).id("used");
            let row = match self.usage_kept().why_not() {
                Some(why) => row.child(ui::quiet(why, cx)),
                None => row.child(busy("Asking your gateway", cx)),
            };
            return section_with(title, div(), [row]);
        };
        if used.tokens == 0 {
            let with = could_start_with(&self.hub.read(cx).index, id);
            let start = with.map(|id| {
                ui::button("new-with", "New thread", ui::Weight::Plain, cx).on_click(
                    cx.listener(move |shell, _, window, cx| shell.new_thread_with(id, window, cx)),
                )
            });
            let row = panel(cx).min_h(px(52.)).justify_between();
            let row = row.child(ui::quiet("Nothing used", cx)).children(start);
            return section_with(title, div(), [row.id("used")]);
        }
        let tokens = format!("{} tokens", formatting::tokens(used.tokens));
        let mut all = match &used.billed {
            Some(cost) => format!("{cost}, {tokens}"),
            None => tokens,
        };
        let hub = self.hub.read(cx);
        let its = self.usage_kept();
        let uncounted = its
            .here()
            .map_or_else(Vec::new, |kept| usage::uncounted(&hub.index, kept, id));
        let uncounted: Vec<_> = uncounted.iter().map(|it| hub.device_name(*it)).collect();
        if let Some(without) = usage::without(&uncounted) {
            all = format!("{all}, without {without}");
        }
        let look = look(cx);
        let chart = panel(cx)
            .p(px(16.))
            .id("used")
            .role(Role::Link)
            .named("Activity of this profile")
            .tab_index(0)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let its = Asked {
                    profile: Some(id),
                    ..Asked::default()
                };
                shell.show_activity(its, window, cx);
            }))
            .child(self.render_days(&used.days, cx));
        let threads = used.heaviest.into_iter().enumerate().map(|(at, heavy)| {
            let to = At::Thread(heavy.thread);
            Row::new(heavy.title)
                .detail(heavy.project)
                .state(formatting::tokens(heavy.tokens), cx)
                .opens(
                    ("heavy", at),
                    cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)),
                )
                .plain()
                .render(cx)
        });
        let rows: Vec<_> = std::iter::once(chart).chain(threads).collect();
        section_with(title, ui::quiet(all, cx).min_w_0(), rows)
    }

    fn render_days(&self, days: &[Day], cx: &App) -> AnyElement {
        let look = look(cx);
        let most = days.iter().map(|day| day.tokens).max().unwrap_or_default();
        let peak = days.iter().position(|day| day.tokens == most);
        let columns = days.iter().enumerate().map(|(at, day)| {
            let share = day.tokens as f32 / most.max(1) as f32;
            let tokens = formatting::tokens(day.tokens);
            let label = (peak == Some(at)).then(|| {
                ui::quiet(tokens.clone(), cx)
                    .text_size(ui::text::NOTE)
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
                        .relative()
                        .child(crate::chart_marks::vertical_bar(look.ring))
                        .child(
                            crate::chart_marks::vertical_bar(look.text)
                                .absolute()
                                .inset_0()
                                .invisible()
                                .group_hover("day", |bar| bar.visible()),
                        ),
                )
        });
        let ends = [days.first(), days.last()].map(|day| {
            let name = day.map(|day| day.name.clone()).unwrap_or_default();
            ui::quiet(name, cx).text_size(ui::text::NOTE)
        });
        let told: Vec<_> = days
            .iter()
            .map(|day| format!("{} on {}", formatting::tokens(day.tokens), day.name))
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
