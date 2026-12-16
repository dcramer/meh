//! What's been used, by profile, day, project and thread (US3). Each computer keeps its
//! own numbers, so they're asked for when you look.

use crate::{
    look::look,
    names::Named as _,
    panel::{render_bars, render_meter},
    setup::{busy, text},
    shell::{At, Shell, heading},
    ui,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{usage, words};
use meh_link::api::{UsageReport, WorkerCommand};

const DAYS: u64 = 14;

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
        self.fields.usage = Some(vec![]);
        self.fields.usage_waiting = online.len();
        for worker in online {
            let asked = link.ask_worker::<UsageReport>(worker, WorkerCommand::Usage { since_ms });
            self.ask_either(asked, window, cx, |shell, report, _, _| {
                shell.fields.usage_waiting = shell.fields.usage_waiting.saturating_sub(1);
                if let (Ok(report), Some(reports)) = (report, &mut shell.fields.usage) {
                    reports.push(report);
                }
            });
        }
    }

    pub fn render_usage(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let mut content = vec![heading("Usage").into_any_element()];
        let Some(reports) = self
            .fields
            .usage
            .as_ref()
            .filter(|reports| !reports.is_empty())
        else {
            content.push(if self.fields.usage_waiting > 0 {
                busy("Asking your computers", cx)
            } else {
                text(
                    "None of your computers is online, and the numbers stay with them.",
                    cx,
                )
                .into_any_element()
            });
            return page("usage", content);
        };
        let page_ = usage::page(&hub.index, reports, DAYS, meh_client::now_ms());
        content.push(
            text(
                format!("The last {DAYS} days, as each agent reported it."),
                cx,
            )
            .into_any_element(),
        );
        for (at, profile) in page_.profiles.iter().enumerate() {
            let harness = hub
                .index
                .state
                .profiles
                .get(&profile.profile)
                .map(|profile| profile.harness);
            let windows = profile.windows.iter().map(|window| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(match window.left {
                        Some(left) => render_meter(
                            format!("{}-{}", profile.profile, window.name),
                            &format!("{left:.0}% of {} left", window.name),
                            left,
                            cx,
                        ),
                        None => div()
                            .child(format!("{}: not reported", window.name))
                            .into_any_element(),
                    })
                    .child(ui::quiet(window.note.clone(), cx).text_size(px(12.)))
                    // Fewer than this say nothing about a trend.
                    .when(window.used.len() >= 8, |part| {
                        let note = format!("How much was used, over {DAYS} days.");
                        part.child(spark(&window.used, cx))
                            .child(ui::quiet(note, cx).text_size(px(12.)))
                    })
            });
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(16.))
                    .rounded(px(10.))
                    .bg(look.raise)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .children(harness.map(|harness| ui::tile(harness, &look)))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(profile.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(look.quiet)
                                    .text_size(px(13.))
                                    .child(format!("{} tokens", words::tokens(profile.tokens))),
                            ),
                    )
                    .children(windows)
                    .when(profile.on_chatgpt, |part| {
                        let words = "ChatGPT doesn't tell meh how much of your plan is left.";
                        let manage =
                            ui::button(("manage", at), "Manage usage", ui::Weight::Quiet, cx)
                                .on_click(|_, _, cx| cx.open_url(words::CHATGPT_USAGE));
                        part.child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(ui::quiet(words, cx))
                                .child(manage),
                        )
                    })
                    .children(profile.cost.clone().map(|cost| ui::quiet(cost, cx)))
                    .into_any_element(),
            );
        }
        let days: Vec<_> = page_
            .days
            .iter()
            .map(|(_, tokens)| *tokens as f64)
            .collect();
        if days.iter().any(|day| *day > 0.) {
            let most = page_
                .days
                .iter()
                .map(|(_, tokens)| *tokens)
                .max()
                .unwrap_or_default();
            let label = format!("Tokens per day, peaking at {}", words::tokens(most));
            let all = &page_.days;
            let ends = [all.first(), all.last()].map(|day| day.map_or("", |day| day.0.as_str()));
            let say = |at: usize| {
                let (day, tokens) = &all[at];
                format!("{} on {day}", words::tokens(*tokens))
            };
            content.push(
                div()
                    .pt(px(8.))
                    .child(render_bars(&label, &days, ends, say, &self.holes, cx))
                    .into_any_element(),
            );
        }
        content.push(
            self.render_table(
                "By project",
                page_
                    .projects
                    .iter()
                    .map(|(name, tokens)| (None, name.clone(), *tokens)),
                cx,
            ),
        );
        content.push(
            self.render_table(
                "Heaviest threads",
                page_
                    .threads
                    .iter()
                    .map(|(id, title, tokens)| (Some(At::Thread(*id)), title.clone(), *tokens)),
                cx,
            ),
        );
        page("usage", content)
    }

    fn render_table(
        &self,
        name: &'static str,
        rows: impl Iterator<Item = (Option<At>, String, u64)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let rows: Vec<_> = rows
            .enumerate()
            .map(|(at, (to, title, tokens))| {
                let row = div()
                    .id((name, at))
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .mx(px(-8.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(look.quiet)
                            .child(words::tokens(tokens)),
                    );
                match to {
                    Some(to) => row
                        .role(Role::Link)
                        .named(title)
                        .cursor_pointer()
                        .hover(|style| style.bg(look.raise))
                        .on_click(
                            cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)),
                        ),
                    None => row,
                }
            })
            .collect();
        if rows.is_empty() {
            return div().into_any_element();
        }
        div()
            .pt(px(8.))
            .flex()
            .flex_col()
            .child(ui::label(name, cx).pb(px(4.)))
            .children(rows)
            .into_any_element()
    }
}

/// How full the window was over time, from 0 to 100.
fn spark(used: &[f64], cx: &App) -> AnyElement {
    let look = look(cx);
    let step = used.len().div_ceil(80);
    let bars = used.chunks(step).map(|part| {
        let most = part.iter().copied().fold(0., f64::max);
        div()
            .flex_1()
            .h(relative((most / 100.).clamp(0.02, 1.) as f32))
            .rounded_t(px(2.))
            .bg(look.faint)
    });
    div()
        .h(px(28.))
        .flex()
        .items_end()
        .gap(px(1.))
        .children(bars)
        .into_any_element()
}

/// A page of settings or numbers: one column that scrolls. Each `name` keeps its own
/// place, so a new page starts at the top.
pub fn page(name: impl Into<SharedString>, content: Vec<AnyElement>) -> AnyElement {
    let name = name.into();
    div()
        .id(name.clone())
        .size_full()
        .overflow_y_scrollbar()
        .id(name)
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w_full()
                .max_w(px(748.))
                .px(px(24.))
                .pt(px(28.))
                .pb(px(48.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(content),
        )
        .into_any_element()
}
