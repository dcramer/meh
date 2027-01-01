use crate::{app_state::AppState, icons::Picture, motion, shell::Shell, theme::look, ui};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    project_icon::ProjectIcon,
    project_page::Icon,
    space_icon::{Mark, SpaceIcon},
};

pub const IN_A_ROW: Pixels = px(28.);
pub const ON_ITS_OWN: Pixels = px(32.);
const INSIDE_A_TILE: f32 = 0.72;
const GLYPH_IN_A_TILE: f32 = 0.72;

pub fn tile_radius(size: Pixels) -> Pixels {
    px((f32::from(size) * 0.25).clamp(3., 8.))
}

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
        return tile(meh_client::icons::CONNECTOR, size, cx);
    };
    if !icon.just_came(cx) {
        return space(size).child(drawn(&icon, size, cx));
    }
    let coming = || Animation::new(motion::paced(motion::QUICK, cx)).with_easing(motion::curve());
    let key = |what: &str| SharedString::from(format!("{what}-{}", icon.is.sum));
    let goes = tile(meh_client::icons::CONNECTOR, size, cx)
        .absolute()
        .inset_0();
    let goes = goes.with_animation(key("goes"), coming(), |tile, at| tile.opacity(1. - at));
    let comes = drawn(&icon, size, cx).absolute().inset_0();
    let comes = comes.with_animation(key("comes"), coming(), |icon, at| icon.opacity(at));
    space(size).relative().child(goes).child(comes)
}

fn drawn(icon: &Picture, size: Pixels, cx: &App) -> Div {
    drawn_with_radius(icon, size, corner(size), cx)
}

fn drawn_with_radius(icon: &Picture, size: Pixels, radius: Pixels, cx: &App) -> Div {
    let look = look(cx);
    let fades = icon.fades(look.dark);
    let picture = match fades {
        true => img(icon.image.clone()).size(size * INSIDE_A_TILE),
        false => img(icon.image.clone()).size(size).rounded(radius),
    };
    space(size)
        .when(fades, |tile| tile.rounded(radius).bg(look.text))
        .child(picture)
}

pub fn project_tile_sized(icon: &ProjectIcon, size: Pixels, hub: &AppState, cx: &App) -> Div {
    let px_size = f32::from(size);
    let radius = tile_radius(size);
    let single_font = px((px_size * 0.55).max(7.5));
    let pair_font = px((px_size * 0.45).max(6.5));
    project_tile(icon, size, radius, single_font, pair_font, hub, cx)
}

pub fn project_tile(
    icon: &ProjectIcon,
    size: Pixels,
    radius: Pixels,
    single_font: Pixels,
    pair_font: Pixels,
    hub: &AppState,
    cx: &App,
) -> Div {
    let look = look(cx);
    match icon {
        ProjectIcon::Monogram {
            label,
            tint,
            image,
            glyph,
        } => {
            if let Some(picture) = image.as_ref().and_then(|it| hub.icon_by_sum(&it.sum)) {
                return drawn_with_radius(&picture, size, radius, cx);
            }
            let (bg, fg) = look.project_tint(*tint);
            if let Some(glyph) = glyph {
                return glyph_tile(glyph, (bg, fg), size, radius);
            }
            let font_size = if label.chars().count() == 1 {
                single_font
            } else {
                pair_font
            };
            monogram_tile(label.clone(), (bg, fg), size, radius, font_size)
        }
        ProjectIcon::Chat => space(size).rounded(radius).bg(look.raise_2).child(
            ui::icon(meh_client::icons::CHAT)
                .size(size * GLYPH_IN_A_TILE)
                .text_color(look.quiet),
        ),
    }
}

pub fn space_tile(icon: &SpaceIcon, size: Pixels, hub: &AppState, cx: &App) -> Div {
    let radius = tile_radius(size);
    if let Mark::Image(image) = icon.mark()
        && let Some(picture) = hub.icon_by_sum(&image.sum)
    {
        return drawn_with_radius(&picture, size, radius, cx);
    }
    space_tile_without_image(icon, size, cx)
}

pub fn space_tile_without_image(icon: &SpaceIcon, size: Pixels, cx: &App) -> Div {
    let (ground, ink) = look(cx).project_tint(icon.tint);
    let radius = tile_radius(size);
    let base = space(size).rounded(radius).bg(ground).text_color(ink);
    match icon.mark_without_image() {
        Mark::Glyph(name) => glyph_tile(name, (ground, ink), size, radius),
        Mark::Image(_) => base,
        Mark::Monogram(label) => {
            let px_size = f32::from(size);
            let font_size = if label.chars().count() == 1 {
                px((px_size * 0.55).max(7.5))
            } else {
                px((px_size * 0.45).max(6.5))
            };
            monogram_tile(label.to_owned(), (ground, ink), size, radius, font_size)
        }
    }
}

fn glyph_tile(name: &str, (bg, fg): (Rgba, Rgba), size: Pixels, radius: Pixels) -> Div {
    let glyph = ui::icon(name).size(size * GLYPH_IN_A_TILE).text_color(fg);
    space(size).rounded(radius).bg(bg).child(glyph)
}

fn monogram_tile(
    label: String,
    (bg, fg): (Rgba, Rgba),
    size: Pixels,
    radius: Pixels,
    font_size: Pixels,
) -> Div {
    space(size)
        .rounded(radius)
        .bg(bg)
        .text_color(fg)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(font_size)
        .line_height(size)
        .child(label)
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

#[cfg(test)]
mod tests {
    use crate::logos;
    use meh_client::tabs::SpacePanel;
    use meh_link::icons::GLYPHS;
    use std::prelude::v1::test;

    #[test]
    fn every_icon_a_space_can_have_is_in_the_app() {
        let panels = [
            SpacePanel::Brief,
            SpacePanel::Memory,
            SpacePanel::Files,
            SpacePanel::Settings,
        ];
        let icons = GLYPHS.iter().copied().chain(panels.map(SpacePanel::icon));
        let missing: Vec<_> = icons.filter(|name| !logos::is_ours(name)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
