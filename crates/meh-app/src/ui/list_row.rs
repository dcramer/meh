use super::{Ring as _, corner, icon, text};
use crate::{
    theme::{AppTheme, MONO, look},
    ui_inspector::Named as _,
};
use gpui_kit::*;
use std::fmt::Display;

pub const LIST_ROW_SIDES: f32 = 8.;

pub fn list_row(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .gap(px(12.))
        .px(px(LIST_ROW_SIDES))
        .rounded(corner::CONTROL)
        .text_size(text::CONTROL)
        .line_height(px(20.))
}

pub fn pressable_row(
    row: Stateful<Div>,
    name: impl Into<SharedString>,
    look: &AppTheme,
) -> Stateful<Div> {
    row.role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}

pub fn list_row_button(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    pressable_row(list_row(id), name, &look(cx))
}

pub fn row_name(name: String) -> Div {
    div()
        .flex_none()
        .max_w(relative(0.6))
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .child(name)
}

pub fn row_detail(words: String, look: &AppTheme) -> Div {
    let words = div().truncate().text_color(look.quiet).child(words);
    div().flex_1().min_w_0().child(words)
}

pub fn row_note(words: String, look: &AppTheme) -> Div {
    div()
        .flex_none()
        .text_size(text::NOTE)
        .text_color(look.faint)
        .child(words)
}

pub fn fold_chevron(is_open: bool, look: &AppTheme) -> Svg {
    let name = match is_open {
        true => "chevron-down",
        false => "chevron-right",
    };
    icon(name).size(px(12.)).text_color(look.faint)
}

pub fn added_and_removed((added, removed): (impl Display, impl Display), look: &AppTheme) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(6.))
        .font_family(MONO)
        .text_size(text::NOTE)
        .child(div().text_color(look.added).child(format!("+{added}")))
        .child(div().text_color(look.removed).child(format!("−{removed}")))
}
