use super::{Holes, corner, text};
use crate::theme::look;
use gpui_kit::*;
use std::rc::Rc;

pub fn tip(
    text: impl Into<SharedString>,
    holes: &Holes,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    tip_with(text.into(), holes.clone())
}

pub fn tip_below(
    bottom: Pixels,
    text: impl Into<SharedString>,
    holes: &Holes,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, holes) = (text.into(), holes.clone());
    move |window, cx| {
        let gap = (bottom - window.mouse_position().y).max(px(0.));
        cx.new(|_| Tip {
            text: text.clone(),
            holes: holes.clone(),
            gap,
        })
        .into()
    }
}

pub fn tip_in_list(
    text: impl Into<SharedString>,
    holes: &Holes,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    tip_with(text.into(), Holes(holes.0.clone(), Rc::default()))
}

fn tip_with(
    text: SharedString,
    holes: Holes,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| {
        cx.new(|_| Tip {
            text: text.clone(),
            holes: holes.clone(),
            gap: px(0.),
        })
        .into()
    }
}

struct Tip {
    text: SharedString,
    holes: Holes,
    gap: Pixels,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        if self.holes.1.get() {
            return div();
        }
        let tip = div()
            .relative()
            .max_w(px(360.))
            .px(px(8.))
            .py(px(4.))
            .rounded(corner::CONTROL)
            .bg(look.raise_3)
            .text_color(look.text)
            .font_family(crate::theme::SANS)
            .text_size(text::NOTE)
            .child(self.text.clone())
            .child(self.holes.record());
        div().pt(self.gap).child(tip)
    }
}
