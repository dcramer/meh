use super::{Holes, PRESSED, Ring as _, Spots, corner, icon, tip};
use crate::{
    theme::{button_ground, look},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    icon_button_with(icon(name).text_color(look(cx).quiet), id, label, holes, cx)
}

pub fn icon_toggle(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    on: bool,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let tone = if on { look.text } else { look.quiet };
    icon_button_with(icon(name).text_color(tone), id, label, holes, cx)
        .aria_selected(on)
        .when(on, |button| button.bg(look.raise_3))
}

pub fn icon_button_with(
    icon: impl IntoElement,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let label = label.into();
    div()
        .id(id.into())
        .role(Role::Button)
        .named(label.clone())
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(corner::CONTROL)
        .text_color(look.quiet)
        .cursor_pointer()
        .hover(|style| style.bg(button_ground(&look)).text_color(look.text))
        .active(|style| style.opacity(PRESSED))
        .ring(look.focus)
        .tooltip(tip(label, holes))
        .child(icon)
}

pub fn more(id: impl Into<ElementId>, spots: &Spots, holes: &Holes, cx: &App) -> Stateful<Div> {
    let id = id.into();
    icon_button(id.clone(), "ellipsis", "More", holes, cx)
        .relative()
        .child(spots.record(id))
}
