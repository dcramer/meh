use super::{Holes, PRESSED, Ring as _, Spots, corner, icon, tip, tip_below};
use crate::{
    theme::{button_ground, look},
    titlebar,
    ui_inspector::{Named as _, off},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::theme::Colours;

pub const CLOSE_TAB: f32 = 20.;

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
    let label = label.into();
    icon_button_with_tip(icon, id, label.clone(), label, holes, cx)
}

pub fn icon_button_with_tip(
    icon: impl IntoElement,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    says: impl Into<SharedString>,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name)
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
        .tooltip(tip(says, holes))
        .child(icon)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    MissesSomething,
    Off,
}

pub fn filled_icon_button(
    icon: impl IntoElement,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    readiness: Readiness,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let (ground, tone) = match readiness {
        Readiness::Ready => (look.main, look.ink),
        Readiness::MissesSomething | Readiness::Off => (button_ground(&look), look.faint),
    };
    let button = div().id(id.into());
    let button = match readiness {
        Readiness::Ready | Readiness::MissesSomething => button.cursor_pointer(),
        Readiness::Off => button.children(off(true)),
    };
    button
        .role(Role::Button)
        .named(name)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(corner::CONTROL)
        .bg(ground)
        .text_color(tone)
        .ring_outside(&look)
        .child(icon)
}

pub fn more(id: impl Into<ElementId>, spots: &Spots, holes: &Holes, cx: &App) -> Stateful<Div> {
    let id = id.into();
    icon_button(id.clone(), "ellipsis", "More", holes, cx)
        .relative()
        .child(spots.record(id))
}

pub fn close_button(
    paper: &Colours<Rgba>,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    let ground = paper.raise_3;
    div()
        .id(id)
        .role(Role::Button)
        .named(name)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(corner::CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(ground))
        .ring(paper.focus)
        .child(icon("x").size(px(14.)).text_color(paper.quiet))
}

pub fn close_tab_button(
    id: impl Into<ElementId>,
    title: &str,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(format!("Close {title}"))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(CLOSE_TAB))
        .rounded(corner::CONTROL)
        .text_color(look.quiet)
        .cursor_pointer()
        .hover(move |style| style.bg(button_ground(&look)).text_color(look.text))
        .tooltip(tip_below(px(titlebar::HEADER), "Close tab", holes))
        .child(icon("x").size(px(12.)).text_color(look.quiet))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
