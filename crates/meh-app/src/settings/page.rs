use crate::{shell::Shell, ui};
use gpui_kit::*;

const WIDEST: f32 = 748.;
const SIDES: f32 = 24.;

impl Shell {
    pub fn room_on_a_page(&self, window: &Window) -> f32 {
        self.room_beside(window).min(WIDEST) - SIDES * 2.
    }
}

pub fn page(
    name: impl Into<SharedString>,
    gap: Pixels,
    content: Vec<AnyElement>,
    scroll: &ScrollHandle,
) -> AnyElement {
    let body = div().w_full().flex().flex_col().items_center().child(
        div()
            .flex_none()
            .w_full()
            .max_w(px(WIDEST))
            .px(px(SIDES))
            .pb(px(48.))
            .flex()
            .flex_col()
            .gap(gap)
            .children(content),
    );
    ui::vertical_scroll(name.into(), scroll, body)
        .size_full()
        .into_any_element()
}

pub fn page_header() -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .h(px(48.))
        .pb(px(16.))
}

pub fn centred(content: Div) -> Div {
    let column = content.w_full().max_w(px(WIDEST)).px(px(SIDES));
    div().w_full().flex().justify_center().child(column)
}
