use super::{Ring as _, corner, mono, rows::Open};
use crate::{theme::look, ui_inspector::Named as _};
use gpui_kit::*;

pub fn path_step(
    at: usize,
    label: String,
    name: String,
    is_last: bool,
    open: Option<Open>,
    cx: &App,
) -> Div {
    let look = look(cx);
    let slash = (at > 0).then(|| mono("/").px(px(3.)).text_color(look.faint));
    let words = mono(label).truncate();
    let words = match open {
        None => words.text_color(look.text).into_any_element(),
        Some(open) => words
            .id(("path-step", at))
            .role(Role::Button)
            .named(name)
            .relative()
            .tab_index(0)
            .rounded(corner::SMALL)
            .cursor_pointer()
            .text_color(look.quiet)
            .hover(|style| style.text_color(look.text))
            .ring(look.focus)
            .on_click(open)
            .into_any_element(),
    };
    let step = div().flex().items_center();
    let step = match is_last {
        true => step.min_w_0(),
        false => step.flex_none(),
    };
    step.children(slash).child(words)
}
