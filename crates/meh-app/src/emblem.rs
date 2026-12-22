use crate::{icons::Picture, look::look, motion, shell::Shell, ui};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::project_page::Icon;

pub const IN_A_ROW: Pixels = px(28.);
pub const ON_ITS_OWN: Pixels = px(32.);
const INSIDE_A_TILE: f32 = 0.72;

impl Shell {
    pub fn emblem_of(&self, icon: &Icon, size: Pixels, cx: &App) -> Div {
        match icon {
            Icon::Of(name) => tile(name, size, cx),
            Icon::Extension(name) => tile(name, size, cx),
            Icon::Site(site) => emblem(self.hub.read(cx).icon(site.as_ref()), size, cx),
        }
    }
}

pub fn emblem(icon: Option<Picture>, size: Pixels, cx: &App) -> Div {
    let Some(icon) = icon else {
        return tile("plug", size, cx);
    };
    if !icon.just_came(cx) {
        return space(size).child(drawn(&icon, size, cx));
    }
    let coming = || Animation::new(motion::paced(motion::QUICK, cx)).with_easing(motion::curve());
    let key = |what: &str| SharedString::from(format!("{what}-{}", icon.is.sum));
    let goes = tile("plug", size, cx).absolute().inset_0();
    let goes = goes.with_animation(key("goes"), coming(), |tile, at| tile.opacity(1. - at));
    let comes = drawn(&icon, size, cx).absolute().inset_0();
    let comes = comes.with_animation(key("comes"), coming(), |icon, at| icon.opacity(at));
    space(size).relative().child(goes).child(comes)
}

fn drawn(icon: &Picture, size: Pixels, cx: &App) -> Div {
    let look = look(cx);
    let fades = icon.fades(look.dark);
    let picture = match fades {
        true => img(icon.image.clone()).size(size * INSIDE_A_TILE),
        false => img(icon.image.clone()).size(size).rounded(corner(size)),
    };
    space(size)
        .when(fades, |tile| tile.rounded(corner(size)).bg(look.text))
        .child(picture)
}

pub fn tile(glyph: &str, size: Pixels, cx: &App) -> Div {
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
