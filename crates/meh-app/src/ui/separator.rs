use crate::theme::look;
use gpui_kit::*;

const HEIGHT: f32 = 16.;

pub fn vertical_separator(cx: &App) -> Div {
    div().flex_none().w(px(1.)).h(px(HEIGHT)).bg(look(cx).line)
}
