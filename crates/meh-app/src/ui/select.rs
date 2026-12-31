use super::{Lit as _, PRESSED, Ring as _, Spots, corner, icon, steady, text};
use crate::{
    theme::{button_ground, button_pointed_at, look},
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
    let look = look(cx);
    let label = label.into();
    div()
        .id(id.into())
        .role(Role::Button)
        .named(label.clone())
        .tab_index(0)
        .px(px(9.))
        .h(px(26.))
        .flex()
        .items_center()
        .rounded(corner::CONTROL)
        .text_size(text::CONTROL)
        .cursor_pointer()
        .text_color(if on { look.text } else { look.quiet })
        .lit(on.then_some(look.raise_3), look.raise_2)
        .ring(look.focus)
        .child(steady(label, on))
}
