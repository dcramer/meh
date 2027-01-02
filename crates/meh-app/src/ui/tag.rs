use super::{Ring as _, Weight, button_named, corner, icon, text, width_of};
use crate::{
    theme::{button_ground, look},
    ui_inspector::Named as _,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;

const TAG_SIDES: f32 = 7.;
const CHIP_LIST_MAX_HEIGHT: Pixels = px(108.);

pub fn tag_width(word: &str, window: &Window) -> f32 {
    width_of(word, text::NOTE, FontWeight::NORMAL, window) + TAG_SIDES * 2.
}

pub fn tag(word: impl Into<SharedString>, own: bool, cx: &App) -> Div {
    let look = look(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .h(px(20.))
        .px(px(TAG_SIDES))
        .rounded(corner::SMALL)
        .bg(if own { look.raise_3 } else { look.raise_2 })
        .text_color(if own { look.text } else { look.quiet })
        .text_size(text::NOTE)
        .child(div().min_w_0().truncate().child(word.into()))
}

pub fn tag_off(id: impl Into<ElementId>, name: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    let pointed_at = button_ground(&look);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name.into())
        .tab_index(0)
        .flex()
        .items_center()
        .justify_center()
        .size(px(15.))
        .rounded(corner::SMALL)
        .cursor_pointer()
        .hover(move |style| style.bg(pointed_at))
        .ring(look.focus)
        .child(icon("x").size(px(11.)).text_color(look.quiet))
}

pub fn add_tag(id: impl Into<ElementId>, name: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    button_named(id, name, "Add", Weight::Quiet, cx)
        .h(px(20.))
        .px(px(7.))
        .rounded(corner::SMALL)
        .text_size(text::NOTE)
        .text_color(look(cx).faint)
}

pub fn removable_tag(
    lead: Option<AnyElement>,
    word: impl Into<SharedString>,
    off: Stateful<Div>,
    cx: &App,
) -> Div {
    let look = look(cx);
    let has_lead = lead.is_some();
    div()
        .flex()
        .flex_none()
        .max_w_full()
        .items_center()
        .gap(px(5.))
        .h(px(22.))
        .pl(px(if has_lead { 4. } else { TAG_SIDES }))
        .pr(px(4.))
        .rounded(corner::SMALL)
        .bg(look.raise_3)
        .text_color(look.text)
        .text_size(text::NOTE)
        .children(lead)
        .child(div().min_w_0().truncate().child(word.into()))
        .child(off)
}

pub fn chip_list(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    chips: impl IntoIterator<Item = impl IntoElement>,
) -> Div {
    let list = div()
        .id(id.into())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .max_h(CHIP_LIST_MAX_HEIGHT)
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(chips);
    div().relative().child(list).vertical_scrollbar(scroll)
}

pub fn experimental(cx: &App) -> Div {
    tag("Experimental", false, cx)
}
