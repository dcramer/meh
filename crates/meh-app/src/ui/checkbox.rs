use super::{Ring as _, corner, icon, text};
use crate::{motion, theme::look, ui_inspector::Named as _};
use gpui_kit::prelude::FluentBuilder as _;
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

pub fn checkbox_line(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    let tick = tick_box((id.clone(), "box"), on, cx);
    line(id, tick, label, on, cx).role(Role::CheckBox)
}

pub fn radio_line(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let circle = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded_full()
        .border_1()
        .border_color(if on { look.text } else { look.faint })
        .when(on, |circle| {
            circle.child(div().size(px(6.)).rounded_full().bg(look.text))
        });
    line(id, circle, label, on, cx).role(Role::RadioButton)
}

fn line(
    id: impl Into<ElementId>,
    mark: impl IntoElement,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id.into())
        .named(label.clone())
        .aria_toggled(on.into())
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .py(px(4.))
        .rounded(corner::SMALL)
        .cursor_pointer()
        .text_size(text::CONTROL)
        .ring(look(cx).focus)
        .child(mark)
        .child(div().min_w_0().child(label))
}
