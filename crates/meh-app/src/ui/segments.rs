use crate::{
    theme::look,
    ui::{self, Holes, Ring as _},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn segments(choices: impl IntoIterator<Item = Stateful<Div>>, cx: &App) -> Div {
    let look = look(cx);
    div()
        .flex()
        .flex_none()
        .gap(px(2.))
        .p(px(2.))
        .rounded(ui::corner::CARD)
        .bg(if look.dark { look.deep } else { look.raise_2 })
        .children(choices)
}

pub fn chosen_segment(cx: &App) -> Rgba {
    let look = look(cx);
    if look.dark { look.raise_3 } else { look.ink }
}

pub fn segment(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let words = words.into();
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_selected(on)
        .named(words.clone())
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .h(px(26.))
        .px(px(11.))
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::CONTROL)
        .cursor_pointer()
        .text_color(if on { look.text } else { look.quiet })
        .when(on, |it| it.bg(chosen_segment(cx)))
        .hover(|style| style.text_color(look.text))
        .ring(look.focus)
        .child(ui::steady(words, on))
}

pub fn icon_segment(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    on: bool,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let tone = if on { look.text } else { look.quiet };
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_selected(on)
        .named(label)
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(34.))
        .h(px(26.))
        .rounded(ui::corner::CONTROL)
        .cursor_pointer()
        .when(on, |it| it.bg(chosen_segment(cx)))
        .when(!on, |it| it.hover(|style| style.bg(look.hover)))
        .ring(look.focus)
        .tooltip(ui::tip(label, holes))
        .child(ui::icon(icon).text_color(tone))
}
