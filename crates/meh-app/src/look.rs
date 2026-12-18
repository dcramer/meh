use gpui_kit::{component::Theme, *};
use meh_desktop::prefs;

#[derive(Clone, Copy)]
pub struct Look {
    pub dark: bool,
    pub ink: Rgba,
    pub rail: Rgba,
    pub panel: Rgba,
    pub hover: Rgba,
    pub pick: Rgba,
    pub raise: Rgba,
    pub raise_2: Rgba,
    pub raise_3: Rgba,
    pub pop: Rgba,
    pub bar: Rgba,
    pub branch: Rgba,
    pub line: Rgba,
    pub deep: Rgba,
    pub text: Rgba,
    pub thread: Rgba,
    pub quiet: Rgba,
    pub faint: Rgba,
    pub code: Rgba,
    pub needs_you: Rgba,
    pub news: Rgba,
    pub failed: Rgba,
    pub added: Rgba,
    pub removed: Rgba,
    pub added_row: Rgba,
    pub removed_row: Rgba,
    pub focus: Rgba,
}

impl Global for Look {}

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";
pub const SLAB: &str = "Besley";

const DARK: Look = Look {
    dark: true,
    ink: hex(0x191a1d),
    rail: hex(0x0c0d0e),
    panel: hex(0x1e1f22),
    hover: hex(0x16171a),
    pick: hex(0x2c2d32),
    raise: hex(0x232428),
    raise_2: hex(0x2c2d32),
    raise_3: hex(0x35373c),
    pop: hex(0x26272b),
    bar: hex(0x5b5d64),
    branch: hex(0x3a3c42),
    line: hex(0x303237),
    deep: hex(0x111214),
    text: hex(0xf1efeb),
    thread: hex(0xc4c2bd),
    quiet: hex(0xa3a19c),
    faint: hex(0x8f8d88),
    code: hex(0xcfcdc8),
    needs_you: hex(0xf0b341),
    news: hex(0x7cc4dc),
    failed: hex(0xef7b62),
    added: hex(0x7fb2ee),
    removed: hex(0xefa06a),
    added_row: hex(0x15253a),
    removed_row: hex(0x2c1e12),
    focus: hex(0xbfd8ea),
};

const LIGHT: Look = Look {
    dark: false,
    ink: hex(0xffffff),
    rail: hex(0xebe9e5),
    panel: hex(0xf8f7f5),
    hover: hex(0xe5e3de),
    pick: hex(0xd3d0c9),
    raise: hex(0xf4f3f0),
    raise_2: hex(0xe8e6e1),
    raise_3: hex(0xdddbd5),
    pop: hex(0xffffff),
    bar: hex(0xaeaca5),
    branch: hex(0xc2bfb8),
    line: hex(0xdcdad4),
    deep: hex(0xf7f6f4),
    text: hex(0x1b1c1e),
    thread: hex(0x47464a),
    quiet: hex(0x5e5c57),
    faint: hex(0x65635d),
    code: hex(0x333438),
    needs_you: hex(0xb87503),
    news: hex(0x1b7a99),
    failed: hex(0xc4412a),
    added: hex(0x1c5fa8),
    removed: hex(0xa04e0c),
    added_row: hex(0xe2eefb),
    removed_row: hex(0xfbebdc),
    focus: hex(0x1b5e80),
};

impl Look {
    pub fn other_way_round(&self) -> Self {
        if self.dark { LIGHT } else { DARK }
    }
}

pub const fn hex(value: u32) -> Rgba {
    Rgba {
        r: ((value >> 16) & 0xff) as f32 / 255.0,
        g: ((value >> 8) & 0xff) as f32 / 255.0,
        b: (value & 0xff) as f32 / 255.0,
        a: 1.0,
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

pub fn apply(choice: prefs::Look, cx: &mut App) {
    let dark = match choice {
        prefs::Look::Dark => true,
        prefs::Look::Light => false,
        prefs::Look::System => {
            matches!(
                cx.window_appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            )
        }
    };
    let look = if dark { DARK } else { LIGHT };
    cx.set_global(look);
    let mode = if dark {
        component::ThemeMode::Dark
    } else {
        component::ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn apart(one: Rgba, other: Rgba) -> f32 {
        let sides = [one.r - other.r, one.g - other.g, one.b - other.b];
        sides.map(f32::abs).into_iter().fold(0., f32::max) * 255.
    }

    #[test]
    fn what_you_point_at_never_looks_chosen() {
        for look in [DARK, LIGHT] {
            let steps = [
                (look.rail, look.hover, look.pick),
                (look.ink, look.raise_2, look.raise_3),
            ];
            for (ground, pointed, chosen) in steps {
                assert!(apart(ground, pointed) > 5., "you can't see it");
                assert!(apart(pointed, chosen) > 5., "it looks chosen");
                assert!(apart(ground, pointed) < apart(ground, chosen));
            }
        }
    }
}
