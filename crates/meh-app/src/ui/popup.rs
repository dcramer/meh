use super::{Holes, Outlined as _, corner, text};
use crate::{
    motion,
    theme::{button_pointed_at, look},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub const MENU: Pixels = px(236.);

pub fn float(
    popup: impl Styled + IntoElement + 'static,
    opened: impl Into<ElementId>,
    holes: &Holes,
    cx: &App,
) -> Div {
    let popup = motion::arrive(popup, opened, motion::QUICK, cx);
    still(popup, holes)
}

pub fn still(popup: impl IntoElement, holes: &Holes) -> Div {
    div().relative().child(holes.record()).child(popup)
}

pub fn popup(cx: &App) -> Div {
    let look = look(cx);
    div()
        .relative()
        .occlude()
        .flex()
        .flex_col()
        .rounded(corner::FRAME)
        .outlined(&look)
        .bg(look.pop)
        .text_color(look.text)
        .text_size(text::CONTROL)
        .p(px(6.))
}

pub fn item(id: impl Into<ElementId>, chosen: bool, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::MenuItem)
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(30.))
        .px(px(9.))
        .rounded(corner::CONTROL)
        .cursor_pointer()
        .when(chosen, |row| row.bg(button_pointed_at(&look)))
}

pub fn shade_colour(cx: &App) -> Hsla {
    let look = look(cx);
    match look.dark {
        true => Hsla::from(look.rail).opacity(0.6),
        false => Hsla::from(look.text).opacity(0.25),
    }
}

pub fn shade(cx: &App) -> Div {
    div().absolute().inset_0().occlude().bg(shade_colour(cx))
}
