use super::Ring as _;
use crate::{
    motion,
    theme::{look, mix},
    ui_inspector::Named as _,
};
use gpui_kit::*;

pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let id = id.into();
    let share = if on { 1. } else { 0. };
    div()
        .id(id.clone())
        .role(Role::Switch)
        .aria_toggled(on.into())
        .named(label.into())
        .tab_index(0)
        .flex_none()
        .w(px(34.))
        .h(px(20.))
        .rounded_full()
        .cursor_pointer()
        .ring_outside(&look)
        .child(motion::follow(
            div().size_full().rounded_full().p(px(2.)),
            (id, "knob"),
            share,
            move |track, on| {
                let knob = div()
                    .size(px(16.))
                    .ml(px(14. * on))
                    .rounded_full()
                    .bg(mix(look.quiet, look.ink, on));
                track.bg(mix(look.raise_3, look.main, on)).child(knob)
            },
            cx,
        ))
}
