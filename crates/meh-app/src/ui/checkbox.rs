use super::{corner, icon};
use crate::{motion, theme::look, ui_inspector::Named as _};
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    Off,
    Some,
    On,
}

impl From<bool> for Tick {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    checkbox_of(id, label, on.into(), cx)
}

pub fn checkbox_of(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tick: Tick,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    ticked(id, tick, cx)
        .role(Role::CheckBox)
        .named(label.into())
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.border_color(look.text))
        .focus_visible(|style| style.border_color(look.focus))
}

pub fn tick_box(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    ticked(id, on.into(), cx)
}

fn ticked(id: impl Into<ElementId>, tick: Tick, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    let id = id.into();
    let share = if tick == Tick::Off { 0. } else { 1. };
    let sign = if tick == Tick::Some { "minus" } else { "check" };
    let tick = icon(sign).size(px(12.)).text_color(look.text);
    div()
        .id(id.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded(corner::SMALL)
        .border_1()
        .border_color(look.faint)
        .child(motion::follow(
            tick,
            (id, "tick"),
            share,
            |tick, on| {
                let scale = 0.5 + 0.5 * on;
                tick.opacity(on)
                    .with_transformation(Transformation::scale(size(scale, scale)))
            },
            cx,
        ))
}
