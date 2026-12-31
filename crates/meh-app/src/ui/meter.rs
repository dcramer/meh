use super::{Holes, quiet, text, tip};
use crate::theme::AppTheme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub const OLD: f32 = 0.6;

pub fn meter(left: f64, width: f32, old: bool, look: &AppTheme) -> Div {
    let share = (left / 100.).clamp(0., 1.) as f32;
    div()
        .flex_none()
        .w(px(width))
        .when(old, |meter| meter.opacity(OLD))
        .child(crate::chart_marks::meter_static(share, look.quiet, 1))
}

pub fn why_old(why: String, holes: &Holes, cx: &App) -> Stateful<Div> {
    quiet(why.clone(), cx)
        .id("why-old")
        .min_w_0()
        .truncate()
        .text_size(text::NOTE)
        .tooltip(tip(why, holes))
}
