use super::{Ring as _, Weight, button_named, corner, icon, text, width_of};
use crate::{
    theme::{button_ground, look},
    ui_inspector::Named as _,
};
use gpui_kit::*;

const TAG_SIDES: f32 = 7.;

pub fn tag_width(word: &str, window: &Window) -> f32 {
    width_of(word, text::NOTE, FontWeight::NORMAL, window) + TAG_SIDES * 2.
}

pub fn tag(word: impl Into<SharedString>, own: bool, cx: &App) -> Div {
    let look = look(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .h(px(20.))
        .px(px(TAG_SIDES))
        .rounded(corner::SMALL)
        .bg(if own { look.raise_3 } else { look.raise_2 })
        .text_color(if own { look.text } else { look.quiet })
        .text_size(text::NOTE)
        .child(div().min_w_0().truncate().child(word.into()))
}

pub fn tag_off(id: impl Into<ElementId>, name: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    let pointed_at = button_ground(&look);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name.into())
        .tab_index(0)
        .flex()
        .items_center()
        .justify_center()
        .size(px(15.))
        .rounded(corner::SMALL)
        .cursor_pointer()
        .hover(move |style| style.bg(pointed_at))
        .ring(look.focus)
        .child(icon("x").size(px(11.)).text_color(look.quiet))
}

pub fn add_tag(id: impl Into<ElementId>, name: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    button_named(id, name, "Add", Weight::Quiet, cx)
        .h(px(20.))
        .px(px(7.))
        .rounded(corner::SMALL)
        .text_size(text::NOTE)
        .text_color(look(cx).faint)
}

pub fn experimental(cx: &App) -> Div {
    tag("Experimental", false, cx)
}
