use super::icon;
use crate::theme::{MONO, look};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::sizes::TextSizes;

const SIZES: TextSizes = TextSizes::DESKTOP;

pub const TITLE: Pixels = px(SIZES.title);
pub const DIALOG_TITLE: Pixels = px(SIZES.dialog_title);
pub const BODY: Pixels = px(SIZES.body);
pub const CONTROL: Pixels = px(SIZES.control);
pub const LABEL: Pixels = px(SIZES.label);
pub const NOTE: Pixels = px(SIZES.note);
pub const FINE: Pixels = px(SIZES.fine);

pub fn even_digits() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

pub fn steady(label: SharedString, on: bool) -> Div {
    let widest = div().invisible().font_weight(FontWeight::SEMIBOLD);
    div()
        .relative()
        .flex_none()
        .child(widest.child(label.clone()))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .when(on, |label| label.font_weight(FontWeight::SEMIBOLD))
                .child(label),
        )
}

pub fn mono(text: impl Into<SharedString>) -> Div {
    div().font_family(MONO).text_size(NOTE).child(text.into())
}

pub fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_color(look(cx).quiet)
        .text_size(CONTROL)
        .child(text.into())
}

pub fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_color(look(cx).quiet)
        .text_size(NOTE)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn card_title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(CONTROL)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(TITLE)
        .line_height(relative(1.2))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn text(words: impl Into<SharedString>, cx: &App) -> Div {
    quiet(words, cx).line_height(relative(1.5))
}

pub fn gets(words: &'static str, cx: &App) -> AnyElement {
    div()
        .flex()
        .gap(px(8.))
        .items_start()
        .text_size(CONTROL)
        .line_height(relative(1.5))
        .child(
            div()
                .pt(px(2.))
                .child(icon("lock").text_color(look(cx).quiet)),
        )
        .child(div().min_w_0().child(words))
        .into_any_element()
}

pub fn width_of(words: &str, size: Pixels, weight: FontWeight, window: &Window) -> f32 {
    let run = TextRun {
        len: words.len(),
        font: Font {
            weight,
            ..font(crate::theme::SANS)
        },
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let words = SharedString::from(words.to_owned());
    let text = window.text_system();
    let line = text.shape_line(words, size, &[run], None);
    f32::from(line.width).ceil()
}
