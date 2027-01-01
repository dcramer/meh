use super::{Holes, Ring as _, corner, icon, text, tip, turning, width_of};
use crate::{
    theme::{button_ground, button_pointed_at, look},
    ui_inspector::{Named as _, off},
};
use gpui_kit::*;
use meh_client::theme::Colours;

const BUTTON_SIDES: f32 = 11.;
const COMPACT_SIDES: f32 = 9.;
const BUTTON_EDGE: f32 = 1.;
pub const PRESSED: f32 = 0.7;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Main,
    Danger,
    SubtleDanger,
    Plain,
    Quiet,
    Subtle,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    weight: Weight,
    cx: &App,
) -> Stateful<Div> {
    let label = label.into();
    button_named(id, label.clone(), label, weight, cx)
}

pub fn button_named(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    weight: Weight,
    cx: &App,
) -> Stateful<Div> {
    button_on(&look(cx), id, name, label, weight)
}

pub fn button_on(
    look: &Colours<Rgba>,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    weight: Weight,
) -> Stateful<Div> {
    button_led_by(None, look, id, name, label, weight)
}

pub fn button_with_icon(
    id: impl Into<ElementId>,
    icon_name: &str,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    weight: Weight,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let lead = icon(icon_name).size(px(14.)).text_color(match weight {
        Weight::Main => look.ink,
        Weight::Danger => look.on_danger,
        Weight::SubtleDanger => look.failed,
        Weight::Plain | Weight::Quiet | Weight::Subtle => look.quiet,
    });
    button_led_by(
        Some(lead.into_any_element()),
        &look,
        id,
        name,
        label,
        weight,
    )
}

pub fn button_with_lead(
    id: impl Into<ElementId>,
    lead: impl IntoElement,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    weight: Weight,
    cx: &App,
) -> Stateful<Div> {
    let lead = Some(lead.into_any_element());
    button_led_by(lead, &look(cx), id, name, label, weight)
}

pub fn steady_button(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    is_off: bool,
    width: Pixels,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let is_working = lead.is_some();
    match (is_off, is_working) {
        (true, true) => disabled_button(id, lead, name, label, cx).text_color(look.quiet),
        (true, false) => disabled_button(id, lead, name, label, cx),
        (false, _) => button_led_by(lead, &look, id, name, label, Weight::Plain),
    }
    .justify_center()
    .w(width)
}

pub fn disabled_button(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px(px(BUTTON_SIDES))
        .rounded(corner::CONTROL)
        .text_size(text::CONTROL)
        .ring(look.focus)
        .bg(button_ground(&look))
        .cursor_default()
        .text_color(look.faint)
        .children(off(true))
        .children(lead)
        .child(div().min_w_0().truncate().child(label.into()))
}

pub fn pressable_chip(
    chip: Stateful<Div>,
    name: impl Into<SharedString>,
    is_main: bool,
    look: &Colours<Rgba>,
) -> Stateful<Div> {
    chip.role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .ring(look.focus)
        .hover(|style| match is_main {
            true => style.opacity(0.9),
            false => style.bg(button_ground(look)).text_color(look.text),
        })
}

fn button_led_by(
    lead: Option<AnyElement>,
    look: &Colours<Rgba>,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    weight: Weight,
) -> Stateful<Div> {
    let label = label.into();
    let (ground, pointed_at) = (button_ground(look), button_pointed_at(look));
    let words = look.text;
    let base = div()
        .id(id.into())
        .role(Role::Button)
        .named(name.into())
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .rounded(corner::CONTROL)
        .text_size(text::CONTROL)
        .cursor_pointer()
        .active(|style| style.opacity(PRESSED))
        .children(lead)
        .child(div().min_w_0().truncate().child(label));
    match weight {
        Weight::Main => base
            .ring_outside(look)
            .px(px(BUTTON_SIDES + BUTTON_EDGE))
            .bg(look.main)
            .text_color(look.ink)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|style| style.opacity(0.9)),
        Weight::Danger => base
            .ring_outside(look)
            .px(px(BUTTON_SIDES + BUTTON_EDGE))
            .bg(look.danger)
            .text_color(look.on_danger)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|style| style.opacity(0.9)),
        Weight::SubtleDanger => {
            let tint = Rgba {
                a: 0.13,
                ..look.failed
            };
            base.ring(look.focus)
                .px(px(BUTTON_SIDES))
                .text_color(look.failed)
                .font_weight(FontWeight::MEDIUM)
                .hover(move |style| style.bg(tint))
        }
        Weight::Plain => base
            .ring(look.focus)
            .px(px(BUTTON_SIDES))
            .bg(ground)
            .text_color(words)
            .hover(|style| style.bg(pointed_at)),
        Weight::Quiet => base
            .ring(look.focus)
            .px(px(BUTTON_SIDES))
            .text_color(words)
            .hover(|style| style.bg(ground)),
        Weight::Subtle => base
            .ring(look.focus)
            .px(px(BUTTON_SIDES))
            .text_color(look.quiet)
            .hover(|style| style.bg(ground).text_color(words)),
    }
}

pub fn toolbar_button(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    name: impl Into<SharedString>,
    label: impl Into<SharedString>,
    says: impl Into<SharedString>,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    button_led_by(lead, &look(cx), id, name, label, Weight::Subtle)
        .compact()
        .occlude()
        .tooltip(tip(says, holes))
}

pub trait Hangs: Styled + Sized {
    fn hangs_left(self) -> Self {
        self.ml(px(-BUTTON_SIDES - BUTTON_EDGE))
    }

    fn hangs_right(self) -> Self {
        self.mr(px(-BUTTON_SIDES - BUTTON_EDGE))
    }
}

impl Hangs for Stateful<Div> {}

pub trait Compact: Styled + Sized {
    fn compact(self) -> Self {
        self.h(px(24.))
            .px(px(COMPACT_SIDES))
            .gap(px(5.))
            .text_size(text::NOTE)
    }

    fn compact_hangs_left(self) -> Self {
        self.compact().ml(px(-COMPACT_SIDES - BUTTON_EDGE))
    }

    fn compact_hangs_right(self) -> Self {
        self.compact().mr(px(-COMPACT_SIDES - BUTTON_EDGE))
    }
}

impl Compact for Stateful<Div> {}

pub trait Unavailable: Styled + ParentElement + InteractiveElement + Sized {
    fn unavailable(self, is: bool, weight: Weight, cx: &App) -> Self {
        if !is {
            return self;
        }
        let look = look(cx);
        let button = match weight {
            Weight::Main | Weight::Danger | Weight::Plain => self.bg(button_ground(&look)),
            Weight::SubtleDanger | Weight::Quiet | Weight::Subtle => self,
        };
        button
            .text_color(look.faint)
            .cursor_default()
            .children(off(true))
    }
}

impl Unavailable for Stateful<Div> {}

pub fn working(is: bool, cx: &App) -> Option<AnyElement> {
    let ring = icon("loader-circle").size(px(13.));
    is.then(|| turning(ring, look(cx).quiet))
}

pub fn button_progress(button: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let progress = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .children(working(true, cx));
    button
        .relative()
        .text_color(transparent_black())
        .child(progress)
}

pub fn button_width(label: &str, window: &Window) -> f32 {
    width_of(label, text::CONTROL, FontWeight::NORMAL, window) + BUTTON_SIDES * 2.
}
