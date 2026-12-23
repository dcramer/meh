use crate::{
    look::look,
    names::Named as _,
    notifications::centred,
    rows::{segment, segments},
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _, busy, heading},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    activity::{
        Asked, Bar, By, Fact, Measure, Opens, Range, Row, agent_facts, bars, beside, headline,
        is_unknown, rows, token_facts, whats_missing,
    },
    query::Shows,
};
use meh_link::api::activity::{Activity, MOST_ROWS};

const CHART: f32 = 140.;
const ROW: f32 = 32.;
const NARROW: usize = 60;
const MEASURE: Pixels = px(124.);

#[derive(Default)]
pub struct View {
    pub asked: Asked,
    measure: Measure,
    by: By,
}

impl Shell {
    pub fn render_activity_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        ui::icon_button("activity", "chart-column", "Activity", &self.holes, cx)
            .when(self.at == At::Activity, |button| button.bg(look.pick))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.show_activity(Asked::default(), window, cx);
            }))
    }

    pub fn show_activity(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.activity.asked = Asked {
            range: self.fields.activity.asked.range,
            ..asked
        };
        self.go(At::Activity, window, cx);
        self.follow_whats_shown(cx);
        cx.notify();
    }

    fn asks_for(&mut self, change: impl FnOnce(&mut View), cx: &mut Context<Self>) {
        change(&mut self.fields.activity);
        self.follow_whats_shown(cx);
        cx.notify();
    }

    pub fn render_activity(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.activity_shown();
        let content = match &shown {
            Shows::Here { answer, .. } | Shows::Before { answer, .. } => {
                let is_old = matches!(shown, Shows::Before { is_slow: true, .. });
                let found = self.render_what_was_done(answer, cx);
                found.when(is_old, |found| found.opacity(ui::OLD))
            }
            Shows::Not { why } => div().child(ui::quiet(why.clone(), cx)),
            Shows::NotYet { is_slow } => {
                div().when(*is_slow, |page| page.child(busy("Asking your gateway", cx)))
            }
        };
        let page = div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .pb(px(40.))
            .child(self.render_activity_head(cx))
            .child(content);
        div()
            .id("activity-page")
            .size_full()
            .overflow_y_scroll()
            .text_color(look(cx).text)
            .text_size(ui::CONTROL)
            .child(centred(page))
            .into_any_element()
    }

    fn render_activity_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let asked = &self.fields.activity.asked;
        let only = asked.only(&self.hub.read(cx).index);
        let only = only.into_iter().map(|(by, name)| {
            let label = format!("Show every {}", by.name().to_lowercase());
            let remove = ui::icon_button(("everything", by as usize), "x", label, &self.holes, cx);
            let remove = remove.on_click(cx.listener(move |shell, _, _, cx| {
                shell.asks_for(|view| view.asked.forget(by), cx);
            }));
            div()
                .flex()
                .items_center()
                .min_w_0()
                .h(px(28.))
                .pl(px(10.))
                .rounded(px(6.))
                .bg(look(cx).raise)
                .child(div().min_w_0().truncate().child(name))
                .child(remove)
        });
        let only: Vec<_> = only.collect();
        let shown = self.activity_shown();
        let as_of = shown
            .here()
            .and_then(|_| shown.as_of().or_else(|| shown.why_not()));
        let as_of = as_of.map(|when| ui::quiet(when, cx).whitespace_nowrap());
        let range = asked.range;
        let ranges =
            Range::ALL.map(|it| {
                segment(("range", it as usize), it.name(), it == range, cx).on_click(cx.listener(
                    move |shell, _, _, cx| shell.asks_for(|view| view.asked.range = it, cx),
                ))
            });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(76.))
            .pt(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(10.))
                    .child(heading("Activity"))
                    .children(only)
                    .children(as_of),
            )
            .child(segments(ranges, cx))
    }

    fn render_what_was_done(&self, found: &Activity, cx: &mut Context<Self>) -> Div {
        let measure = self.fields.activity.measure;
        let bars = bars(found, measure);
        let facts = div()
            .flex()
            .gap(px(36.))
            .child(render_facts("Tokens", token_facts(found), vec![], cx))
            .child(render_facts(
                "Agents",
                agent_facts(found),
                whats_missing(found),
                cx,
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(self.render_measures(found, cx))
            .child(self.render_bars(bars, cx))
            .child(self.render_parts(found, cx))
            .child(facts)
    }

    fn render_measures(
        &self,
        found: &Activity,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = look(cx);
        let chosen = self.fields.activity.measure;
        let each = Measure::ALL.map(|measure| {
            let on = measure == chosen;
            div()
                .id(("measure", measure as usize))
                .role(Role::RadioButton)
                .aria_selected(on)
                .named(measure.name())
                .tab_index(0)
                .flex_1()
                .min_w(MEASURE)
                .p(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .lit(on.then_some(look.raise_2), look.raise)
                .ring(look.focus)
                .child(measure.name())
                .child(
                    div()
                        .text_size(px(24.))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(headline(found, measure)),
                )
                .child(
                    ui::quiet(beside(found, measure), cx)
                        .text_size(px(12.))
                        .truncate(),
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.asks_for(|view| view.measure = measure, cx);
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .mx(px(-10.))
            .children(each)
    }

    fn render_bars(&self, bars: Vec<Bar>, cx: &App) -> impl IntoElement + use<> {
        let look = look(cx);
        let measure = self.fields.activity.measure;
        let between = if bars.len() > NARROW { 0.5 } else { 1. };
        let marks: Vec<_> = bars.iter().map(|bar| bar.mark.clone()).collect();
        let columns = bars.into_iter().enumerate().map(|(at, bar)| {
            let height = if bar.share > 0. {
                (bar.share * CHART).max(2.)
            } else {
                0.
            };
            div()
                .id(("bar", at))
                .group("bar")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .px(px(between))
                .tooltip(ui::tip(bar.says, &self.holes))
                .child(
                    div()
                        .w_full()
                        .max_w(px(24.))
                        .h(px(height))
                        .rounded_t(px(if height >= 4. { 2. } else { 0. }))
                        .bg(look.bar)
                        .group_hover("bar", |bar| bar.bg(look.text)),
                )
        });
        let has_all = marks.iter().all(Option::is_some);
        let marks = marks.into_iter().map(|mark| {
            let mark = mark.map(|mark| {
                div()
                    .absolute()
                    .left_0()
                    .when(has_all, |mark| mark.right_0().text_center())
                    .whitespace_nowrap()
                    .child(ui::quiet(mark, cx).text_size(px(12.)))
            });
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(16.))
                .children(mark)
        });
        div()
            .id("bars")
            .role(Role::Image)
            .aria_label(format!("{} over time", measure.name()))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .h(px(CHART))
                    .flex()
                    .border_b_1()
                    .border_color(look.line)
                    .children(columns),
            )
            .child(div().flex().children(marks))
    }

    fn render_parts(&self, found: &Activity, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = &self.fields.activity;
        let (chosen, measure) = (view.by, view.measure);
        let by = By::ALL.map(|by| {
            segment(("by", by as usize), by.name(), by == chosen, cx).on_click(
                cx.listener(move |shell, _, _, cx| shell.asks_for(|view| view.by = by, cx)),
            )
        });
        let rows = rows(found, &view.asked, chosen, measure);
        let is_empty = rows.is_empty();
        let nothing = match is_unknown(found, measure) {
            true => "Not counted yet",
            false => "Nothing yet",
        };
        let rows = rows.into_iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(at, row)| self.render_part(at, row, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(title(format!("{} by", measure.name())))
                    .child(segments(by, cx)),
            )
            .child(
                div()
                    .h(px(ROW * MOST_ROWS as f32))
                    .mx(px(-8.))
                    .children(rows)
                    .when(is_empty, |all| {
                        all.child(ui::quiet(nothing, cx).px(px(8.)).py(px(7.)))
                    }),
            )
    }

    fn render_part(&self, at: usize, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let line = div()
            .id(("part", at))
            .flex()
            .items_center()
            .gap(px(14.))
            .h(px(ROW))
            .px(px(8.))
            .rounded(px(6.))
            .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
            .child(
                div().w(px(220.)).flex_none().child(
                    div()
                        .h(px(8.))
                        .w(relative(row.share.max(0.01)))
                        .rounded_r(px(4.))
                        .bg(look.bar),
                ),
            )
            .child(ui::quiet(row.says, cx).w(px(72.)).flex_none().text_right());
        let line = match row.opens {
            Opens::Nothing => {
                let line = line.border_1().border_color(transparent_black());
                return line.into_any_element();
            }
            Opens::Thread(thread) => line.on_click(cx.listener(move |shell, _, window, cx| {
                shell.go(At::Thread(thread), window, cx);
            })),
            Opens::Only(asked) => line.on_click(cx.listener(move |shell, _, _, cx| {
                let asked = (*asked).clone();
                shell.asks_for(|view| view.asked = asked, cx);
            })),
        };
        line.role(Role::Link)
            .named(row.name)
            .tab_index(0)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise))
            .ring(look.focus)
            .into_any_element()
    }
}

fn title(words: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(words.into())
}

fn render_facts(
    name: &'static str,
    facts: Vec<Fact>,
    missing: Vec<String>,
    cx: &App,
) -> impl IntoElement + use<> {
    let facts = facts.into_iter().map(|(name, says)| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.))
            .child(name)
            .child(ui::quiet(says, cx))
    });
    let missing = missing
        .into_iter()
        .map(|words| ui::quiet(words, cx).text_size(px(12.)).pt(px(4.)));
    div()
        .flex_1()
        .min_w_0()
        .child(title(name))
        .children(facts)
        .children(missing)
}
