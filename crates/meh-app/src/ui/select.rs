use super::{Lit as _, PRESSED, Ring as _, Spots, corner, highlighted_row, icon, steady, text};
use crate::{
    theme::{AppTheme, button_ground, button_pointed_at, look},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn select(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    words: impl Into<SharedString>,
    spots: &Spots,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let (id, words) = (id.into(), words.into());
    div()
        .id(id.clone())
        .role(Role::Button)
        .named(words.clone())
        .tab_index(0)
        .relative()
        .flex()
        .flex_none()
        .max_w_full()
        .items_center()
        .gap(px(7.))
        .h(px(28.))
        .px(px(8.))
        .rounded(corner::CONTROL)
        .bg(button_ground(&look))
        .text_size(text::CONTROL)
        .cursor_pointer()
        .hover(|style| style.bg(button_pointed_at(&look)))
        .active(|style| style.opacity(PRESSED))
        .ring(look.focus)
        .children(lead)
        .when(!words.is_empty(), |select| {
            select.child(div().min_w_0().truncate().child(words))
        })
        .child(icon("chevron-down").size(px(12.)).text_color(look.quiet))
        .child(spots.record(id))
}

pub fn choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let label = label.into();
    choice_on(&look(cx), id, label.clone(), label, on)
}

pub fn choice_on(
    look: &AppTheme,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let row = div()
        .id(id.into())
        .px(px(9.))
        .h(px(28.))
        .flex()
        .items_center()
        .rounded(corner::CONTROL)
        .text_size(text::CONTROL)
        .text_color(if on { look.text } else { look.quiet });
    highlighted_row(row, name, on, look).child(steady(label.into(), on))
}

pub fn choice_tile(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_toggled(on.into())
        .aria_selected(on)
        .named(name)
        .tab_index(0)
        .p(px(10.))
        .rounded(corner::CARD)
        .cursor_pointer()
        .lit(on.then_some(look.raise_2), look.raise)
        .ring(look.focus)
}
