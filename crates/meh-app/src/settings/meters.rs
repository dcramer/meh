use crate::{motion, theme::look, ui};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::limits::{LOW, Window as Limit};
use meh_proto::id::ProfileId;

pub fn meters(id: ProfileId, limits: Vec<Limit>, cx: &App) -> AnyElement {
    const NARROWEST: f32 = 170.;
    const TWO_IN_A_ROW: f32 = 240.;
    let come_in_pairs = limits.len().is_multiple_of(2);
    let narrowest = if come_in_pairs {
        TWO_IN_A_ROW
    } else {
        NARROWEST
    };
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
            .min_w(px(narrowest))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(ui::CONTROL)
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
    bar_on(look(cx).raise_3, share, level, cx)
}

pub fn bar_on(track: Rgba, share: f32, level: Rgba, cx: &App) -> Div {
    let level = motion::follow(
        div().h_full().rounded_full().bg(level),
        "level",
        share.clamp(0., 1.),
        |level, share| level.w(relative(share)),
        cx,
    );
    let line = div().h(px(6.)).rounded_full().overflow_hidden();
    line.bg(track).child(level)
}
