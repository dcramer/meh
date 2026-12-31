use super::{Weight, button, icon, quiet, sentence, spinner, text};
use crate::{motion, theme::look};
use gpui_kit::*;
use meh_client::empty_states::{Moment, say};

pub fn nothing_found(cx: &App) -> AnyElement {
    quiet(say(Moment::NothingFound, meh_client::now_ms()), cx).into_any_element()
}

pub fn trouble_line(trouble: &str, cx: &App) -> AnyElement {
    div()
        .id("trouble")
        .flex()
        .gap(px(8.))
        .items_start()
        .text_size(text::CONTROL)
        .role(Role::Alert)
        .child(
            div()
                .pt(px(2.))
                .child(icon("x").text_color(look(cx).failed)),
        )
        .child(
            div()
                .min_w_0()
                .line_height(relative(1.5))
                .child(sentence(trouble)),
        )
        .into_any_element()
}

pub fn get_tailscale(cx: &App) -> Stateful<Div> {
    button("tailscale", "Get Tailscale", Weight::Plain, cx)
        .on_click(|_, _, cx| cx.open_url(meh_client::reachability::TAILSCALE))
}

pub fn sign(icon: AnyElement, words: impl Into<SharedString>) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .child(div().pt(px(3.)).child(icon))
        .child(
            div()
                .min_w_0()
                .line_height(relative(1.5))
                .child(words.into()),
        )
        .into_any_element()
}

pub fn done(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let words = words.into();
    let tick = icon("check").size(px(14.)).text_color(look(cx).quiet);
    sign(motion::pop(tick, words.clone(), cx), words)
}

pub fn failed(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    sign(
        icon("x")
            .size(px(14.))
            .text_color(look(cx).failed)
            .into_any_element(),
        words,
    )
}

pub fn busy(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let words = words.into();
    let ring = spinner(&look(cx));
    sign(ring, words)
}
