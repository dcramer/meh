use crate::shell::Shell;
use gpui_kit::component::scroll::ScrollableElement as _;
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
    div()
        .id(name.into())
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .vertical_scrollbar(scroll)
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .flex_none()
                .w_full()
                .max_w(px(WIDEST))
                .px(px(SIDES))
                .pt(px(28.))
                .pb(px(48.))
                .flex()
                .flex_col()
                .gap(gap)
                .children(content),
        )
        .into_any_element()
}

pub fn centred(content: Div) -> Div {
    let column = content.w_full().max_w(px(WIDEST)).px(px(SIDES));
    div().w_full().flex().justify_center().child(column)
}
