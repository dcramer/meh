use super::Ring as _;
use crate::{
    theme::look,
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn icon_colour_dot(
    id: impl Into<ElementId>,
    tint: u8,
    on: bool,
    is_off: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let (ground, _) = look.project_tint(tint);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(format!("Icon colour {}", tint + 1))
        .aria_selected(on)
        .flex_none()
        .size(px(20.))
        .rounded_full()
        .bg(ground)
        .ring(look.focus)
        .when(!is_off, |dot| dot.tab_index(0).cursor_pointer())
        .when(is_off, |dot| dot.opacity(0.5))
        .children(ui_inspector::off(is_off))
        .border_2()
        .border_color(if on { look.text } else { ground })
}
