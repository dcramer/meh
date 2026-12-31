use crate::{
    theme::look,
    ui::{self, Holes, Ring as _},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const SEGMENT: f32 = 24.;
pub const SEGMENT_SIDES: f32 = 10.;
pub const SEGMENTS_GAP: f32 = 2.;
pub const SEGMENTS_EDGE: f32 = 2.;

pub fn segments(choices: impl IntoIterator<Item = Stateful<Div>>, cx: &App) -> Div {
    let look = look(cx);
    div()
        .flex()
        .flex_none()
        .gap(px(SEGMENTS_GAP))
        .p(px(SEGMENTS_EDGE))
        .rounded(ui::corner::CARD)
        .bg(if look.dark { look.deep } else { look.raise_2 })
        .children(choices)
}

fn chosen_segment(cx: &App) -> Rgba {
    let look = look(cx);
    if look.dark { look.raise_3 } else { look.ink }
}

pub fn segment(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    segment_led_by(None, id, words, on, cx)
}

pub fn segment_with_icon(
    id: impl Into<ElementId>,
    icon: &str,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let tone = if on { look.text } else { look.quiet };
    let lead = ui::icon(icon).size(px(14.)).text_color(tone);
    segment_led_by(Some(lead), id, words, on, cx)
}

fn segment_led_by(
    lead: Option<Svg>,
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let words = words.into();
    segment_tile(id, words.clone(), on, cx)
        .items_center()
        .gap(px(6.))
        .h(px(SEGMENT))
        .px(px(SEGMENT_SIDES))
        .text_color(if on { look.text } else { look.quiet })
        .active(|style| style.opacity(ui::PRESSED))
        .children(lead)
        .child(ui::steady(words, on))
}

pub fn segment_tile(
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
        .relative()
        .flex()
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::CONTROL)
        .cursor_pointer()
        .when(on, |it| it.bg(chosen_segment(cx)))
        .hover(|style| style.text_color(look.text))
        .ring(look.focus)
}

pub fn icon_segment(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    tip: impl Into<SharedString>,
    on: bool,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let tone = if on { look.text } else { look.quiet };
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_toggled(on.into())
        .aria_selected(on)
        .named(label)
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(34.))
        .h(px(SEGMENT))
        .rounded(ui::corner::CONTROL)
        .cursor_pointer()
        .when(on, |it| it.bg(chosen_segment(cx)))
        .when(!on, |it| it.hover(|style| style.bg(look.hover)))
        .active(|style| style.opacity(ui::PRESSED))
        .ring(look.focus)
        .tooltip(ui::tip(tip, holes))
        .child(ui::icon(icon).text_color(tone))
}
