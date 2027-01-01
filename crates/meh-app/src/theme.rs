use crate::mascot_renderer::Sky;
use gpui_kit::{
    component::{Theme as Component, input::CursorBlink},
    *,
};
use meh_client::theme::{self, Colour, Colours, Engraved, Syntax, Theme};
use meh_proto::pr::display::Tone;
use std::{ops::Deref, time::Duration};

#[derive(Clone, Copy)]
pub struct AppTheme {
    pub dark: bool,
    pub its: theme::ThemePalette,
    pub terminal: [Rgba; 16],
    pub syntax: Syntax<Rgba>,
    pub moon: Sky,
    pub sun: Sky,
    colours: Colours<Rgba>,
}

impl Global for AppTheme {}

impl Deref for AppTheme {
    type Target = Colours<Rgba>;

    fn deref(&self) -> &Self::Target {
        &self.colours
    }
}

const CARET_BLINKS_EVERY: Duration = Duration::from_millis(500);
const CARET_RESTS_AFTER: Duration = Duration::from_secs(10);

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";
pub const SLAB: &str = "Besley";

fn drawn(Colour(colour): Colour) -> Rgba {
    rgb(colour)
}

impl From<theme::ThemePalette> for AppTheme {
    fn from(its: theme::ThemePalette) -> Self {
        let sky = |Engraved { ground, ink }| Sky {
            ground: drawn(ground),
            ink: drawn(ink),
        };
        Self {
            dark: its.is_dark,
            its,
            terminal: its.terminal.map(drawn),
            syntax: its.syntax.each(drawn),
            moon: sky(its.moon),
            sun: sky(its.sun),
            colours: its.colours.each(drawn),
        }
    }
}

impl AppTheme {
    pub fn beside(&self, is_chosen: bool) -> Rgba {
        if is_chosen { self.quiet } else { self.faint }
    }

    pub fn tone(&self, tone: Tone) -> Rgba {
        match tone {
            Tone::Quiet => self.quiet,
            Tone::Open => self.open,
            Tone::Failed => self.failed,
            Tone::Queued => self.needs_you,
            Tone::Merged => self.merged,
        }
    }

    pub fn other_way_round(&self) -> Colours<Rgba> {
        self.its.other_way_round().each(drawn)
    }

    pub fn on_panel(mut self) -> Self {
        self.colours.panel = self.colours.ink;
        self
    }
}

const FAINT_ON_ANY_GROUND: f32 = 0.065;

pub fn faint_ground(on: &Colours<Rgba>) -> Rgba {
    Rgba {
        a: FAINT_ON_ANY_GROUND,
        ..on.text
    }
}

pub fn button_ground(on: &Colours<Rgba>) -> Rgba {
    Rgba {
        a: theme::BUTTON as f32,
        ..on.button_tint
    }
}

pub fn menu_row_ground(on: &Colours<Rgba>, is_chosen: bool) -> Rgba {
    match is_chosen {
        true => on.pop.blend(button_pointed_at(on)),
        false => on.pop,
    }
}

pub fn button_pointed_at(on: &Colours<Rgba>) -> Rgba {
    Rgba {
        a: theme::BUTTON_POINTED_AT as f32,
        ..on.button_tint
    }
}

pub fn mix(from: Rgba, to: Rgba, at: f32) -> Rgba {
    let between = |from: f32, to: f32| from + (to - from) * at.clamp(0., 1.);
    Rgba {
        r: between(from.r, to.r),
        g: between(from.g, to.g),
        b: between(from.b, to.b),
        a: between(from.a, to.a),
    }
}

pub fn look(cx: &App) -> AppTheme {
    *cx.global::<AppTheme>()
}

pub fn load_fonts(cx: &App) -> anyhow::Result<()> {
    let fonts: [&'static [u8]; 6] = [
        include_bytes!("../fonts/Geist-Regular.ttf"),
        include_bytes!("../fonts/Geist-Medium.ttf"),
        include_bytes!("../fonts/Geist-SemiBold.ttf"),
        include_bytes!("../fonts/GeistMono-Regular.ttf"),
        include_bytes!("../fonts/GeistMono-SemiBold.ttf"),
        include_bytes!("../fonts/Besley-ExtraBold.ttf"),
    ];
    cx.text_system()
        .add_fonts(fonts.into_iter().map(Into::into).collect())
}

pub fn apply(theme: Theme, cx: &mut App) {
    let system_is_dark = matches!(
        cx.window_appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let look = AppTheme::from(theme::ThemePalette::of(theme, system_is_dark));
    cx.set_global(look);
    let mode = if look.dark {
        component::ThemeMode::Dark
    } else {
        component::ThemeMode::Light
    };
    Component::change(mode, None, cx);
    Component::update(cx, |theme| {
        theme.font_family = SANS.into();
        theme.mono_font_family = MONO.into();
        theme.font_size = px(15.);
        theme.radius = px(6.);
        theme.radius_lg = px(10.);
        theme.focus_ring = false;
        theme.cursor_blink =
            CursorBlink::blinking(CARET_BLINKS_EVERY).with_idle_timeout(CARET_RESTS_AFTER);
        let colors = &mut theme.colors;
        colors.background = look.ink.into();
        colors.foreground = look.text.into();
        colors.muted_foreground = look.quiet.into();
        colors.border = look.line.into();
        colors.input = look.line.into();
        colors.caret = look.text.into();
        colors.ring = look.focus.into();
        let mut selection = look.news;
        selection.a = 0.35;
        colors.selection = selection.into();
        colors.popover = look.raise.into();
        colors.popover_foreground = look.text.into();
    });
}

#[cfg(test)]
mod tests {
    use super::{AppTheme, Theme, button_ground, button_pointed_at, theme};
    use gpui_kit::Rgba;
    use meh_client::theme::Colour;

    fn seen(over: Rgba, ground: Rgba) -> Colour {
        let part = |over_it: f32, under: f32| {
            let part = over_it * over.a + under * (1. - over.a);
            (part * 255.).round() as u32
        };
        let (r, g, b) = (
            part(over.r, ground.r),
            part(over.g, ground.g),
            part(over.b, ground.b),
        );
        Colour(r << 16 | g << 8 | b)
    }

    #[test]
    fn a_button_can_be_told_from_all_it_is_on_and_read_there() {
        for theme in Theme::ALL {
            for system_is_dark in [false, true] {
                let look = AppTheme::from(theme::ThemePalette::of(theme, system_is_dark));
                let grounds = [look.ink, look.panel, look.raise, look.pop, look.raise_2];
                let paper = look.other_way_round();
                let all = grounds.map(|ground| (*look, ground));
                for (its, ground) in all.into_iter().chain([(paper, paper.ink)]) {
                    let name = theme.name();
                    let under = seen(ground, ground);
                    let button = seen(button_ground(&its), ground);
                    let pointed_at = seen(button_pointed_at(&its), ground);
                    let found = button.contrast(under);
                    assert!(found >= 1.13, "{name}: {found} on {under}");
                    let found = pointed_at.contrast(button);
                    assert!(found >= 1.06, "{name}: {found} when pointed at");
                    let words = seen(its.text, ground);
                    for (on, least) in [(button, 4.5), (pointed_at, 4.)] {
                        let found = words.contrast(on);
                        assert!(found >= least, "{name}: words are {found} on {on}");
                    }
                }
            }
        }
    }
}
