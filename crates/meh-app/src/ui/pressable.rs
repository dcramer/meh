use super::{Lit as _, Ring as _, corner, text};
use crate::{
    theme::{AppTheme, button_ground, button_pointed_at},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn pressable_row(
    row: Stateful<Div>,
    name: impl Into<SharedString>,
    look: &AppTheme,
) -> Stateful<Div> {
    highlighted_row(row, name, false, look)
}

pub fn highlighted_row(
    row: Stateful<Div>,
    name: impl Into<SharedString>,
    on: bool,
    look: &AppTheme,
) -> Stateful<Div> {
    focusable(row.named(name), look).lit(on.then_some(button_pointed_at(look)), button_ground(look))
}

pub fn pressable_with_its_control(row: Stateful<Div>, look: &AppTheme) -> Stateful<Div> {
    row.cursor_pointer()
        .hover(|style| style.bg(button_ground(look)))
}

pub fn selectable_row(
    row: Stateful<Div>,
    name: impl Into<SharedString>,
    on: bool,
    look: &AppTheme,
) -> Stateful<Div> {
    let row = focusable(row.named(name), look);
    match on {
        true => row.bg(look.pick).text_color(look.text),
        false => row
            .text_color(look.quiet)
            .hover(|style| style.bg(look.hover)),
    }
}

pub fn quiet_row(
    row: Stateful<Div>,
    name: impl Into<SharedString>,
    look: &AppTheme,
) -> Stateful<Div> {
    focusable(row.named(name), look)
        .text_color(look.faint)
        .hover(|style| style.bg(look.hover).text_color(look.text))
}

pub fn text_link(words: Stateful<Div>, look: &AppTheme) -> Stateful<Div> {
    focusable(words, look)
        .role(Role::Link)
        .hover(|style| style.text_color(look.text))
}

pub fn underlined_link(
    words: Stateful<Div>,
    name: impl Into<SharedString>,
    look: &AppTheme,
) -> Stateful<Div> {
    focusable(words.named(name), look)
        .role(Role::Link)
        .text_color(look.text)
        .hover(Styled::underline)
}

pub fn fold_head(
    head: Stateful<Div>,
    name: impl Into<SharedString>,
    is_open: bool,
    look: &AppTheme,
) -> Stateful<Div> {
    fold_head_in_list(head, name, is_open, look).tab_index(0)
}

pub fn fold_head_in_list(
    head: Stateful<Div>,
    name: impl Into<SharedString>,
    is_open: bool,
    look: &AppTheme,
) -> Stateful<Div> {
    clickable(head, name)
        .role(Role::Button)
        .aria_expanded(is_open)
        .ring(look.focus)
}

pub const TAB: f32 = 28.;

pub fn tab(tab: Stateful<Div>, active: bool, look: &AppTheme) -> Stateful<Div> {
    let ground = button_ground(look);
    tab.occlude()
        .when(active, |tab| tab.text_color(look.text))
        .when(!active, |tab| {
            tab.text_color(look.quiet)
                .cursor_pointer()
                .hover(move |style| style.bg(ground).text_color(look.text))
        })
}

pub fn pane_tab(
    it: Stateful<Div>,
    name: impl Into<SharedString>,
    active: bool,
    look: &AppTheme,
) -> Stateful<Div> {
    tab(clickable(it, name), active, look)
        .role(Role::Button)
        .h(px(TAB))
        .rounded(corner::CONTROL)
        .text_size(text::LABEL)
        .when(active, |tab| {
            tab.bg(look.raise_2).font_weight(FontWeight::MEDIUM)
        })
}

pub fn clickable(it: Stateful<Div>, name: impl Into<SharedString>) -> Stateful<Div> {
    it.named(name).cursor_pointer()
}

fn focusable(it: Stateful<Div>, look: &AppTheme) -> Stateful<Div> {
    it.role(Role::Button)
        .tab_index(0)
        .cursor_pointer()
        .ring(look.focus)
}
