use crate::engraving::Sky;
use gpui_kit::{component::Theme as Component, *};
use meh_client::{
    look::{self, Colour, Colours, Engraved, Theme},
    pull_request::Tone,
};
use std::ops::Deref;

#[derive(Clone, Copy)]
pub struct Look {
    pub dark: bool,
    pub its: look::Look,
    pub terminal: [Rgba; 16],
    pub moon: Sky,
    pub sun: Sky,
    colours: Colours<Rgba>,
}

impl Global for Look {}

impl Deref for Look {
    type Target = Colours<Rgba>;

    fn deref(&self) -> &Self::Target {
        &self.colours
    }
}

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";
pub const SLAB: &str = "Besley";

fn drawn(Colour(colour): Colour) -> Rgba {
    rgb(colour)
}

impl From<look::Look> for Look {
    fn from(its: look::Look) -> Self {
        let sky = |Engraved { ground, ink }| Sky {
            ground: drawn(ground),
            ink: drawn(ink),
        };
        Self {
            dark: its.is_dark,
            its,
            terminal: its.terminal.map(drawn),
            moon: sky(its.moon),
            sun: sky(its.sun),
            colours: its.colours.each(drawn),
        }
    }
}

impl Look {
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

pub fn look(cx: &App) -> Look {
    *cx.global::<Look>()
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
    let look = Look::from(look::Look::of(theme, system_is_dark));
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
