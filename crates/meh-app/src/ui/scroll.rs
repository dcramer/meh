use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;

pub fn vertical_scroll(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    content: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .child(
            div()
                .id(id)
                .flex_grow(1.)
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(content),
        )
        .vertical_scrollbar(scroll)
}
