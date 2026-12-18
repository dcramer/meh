use crate::{look::look, ui};
use gpui_kit::*;

pub const IN_A_ROW: Pixels = px(28.);
pub const ON_ITS_OWN: Pixels = px(32.);

pub fn emblem(icon: Option<ImageSource>, size: Pixels, cx: &App) -> Div {
    match icon {
        Some(icon) => space(size).child(img(icon).size(size).rounded(corner(size))),
        None => tile("plug", size, cx),
    }
}

pub fn githubs(size: Pixels, cx: &App) -> Div {
    tile("github", size, cx)
}

fn tile(glyph: &str, size: Pixels, cx: &App) -> Div {
    let look = look(cx);
    let glyph = ui::icon(glyph).size(size * 0.5).text_color(look.quiet);
    space(size)
        .rounded(corner(size))
        .bg(look.raise_3)
        .child(glyph)
}

fn space(size: Pixels) -> Div {
    div()
        .flex()
        .flex_none()
        .size(size)
        .items_center()
        .justify_center()
}

fn corner(size: Pixels) -> Pixels {
    size * 0.25
}
