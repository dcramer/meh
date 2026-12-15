//! Colours, type and the two sizes of corner. Dark and light are both chosen, not
//! flipped, and match the conversation page's.

use gpui_kit::{component::Theme, *};
use meh_client::prefs;

#[derive(Clone, Copy)]
pub struct Look {
    pub dark: bool,
    /// Behind everything.
    pub ink: Rgba,
    /// The sidebar and the panel's edge.
    pub rail: Rgba,
    /// A chosen row or a button on the rail, which `raise` can be too close to.
    pub pick: Rgba,
    pub raise: Rgba,
    pub raise_2: Rgba,
    pub raise_3: Rgba,
    /// A menu, a picker or a dialog, which can be over anything.
    pub pop: Rgba,
    pub tile: Rgba,
    /// In a chart.
    pub bar: Rgba,
    pub line: Rgba,
    pub deep: Rgba,
    pub text: Rgba,
    pub quiet: Rgba,
    pub faint: Rgba,
    pub code: Rgba,
    pub needs_you: Rgba,
    pub running: Rgba,
    pub failed: Rgba,
    pub added: Rgba,
    pub removed: Rgba,
    pub added_row: Rgba,
    pub removed_row: Rgba,
    pub focus: Rgba,
}

impl Global for Look {}

pub const SANS: &str = "Atkinson Hyperlegible Next";
pub const MONO: &str = "Atkinson Hyperlegible Mono";

const DARK: Look = Look {
    dark: true,
    ink: hex(0x161719),
    rail: hex(0x111214),
    pick: hex(0x1f2024),
    raise: hex(0x1f2024),
    raise_2: hex(0x26272b),
    raise_3: hex(0x2e3035),
    pop: hex(0x232428),
    tile: hex(0x3d3f45),
    bar: hex(0x5b5d64),
    line: hex(0x34363b),
    deep: hex(0x101113),
    text: hex(0xeceae6),
    quiet: hex(0xa3a19c),
    faint: hex(0x85837e),
    code: hex(0xcfcdc8),
    needs_you: hex(0xf0b341),
    running: hex(0x7cc4dc),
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
    rail: hex(0xf3f2ef),
    pick: hex(0xe4e2dd),
    raise: hex(0xf3f2ef),
    raise_2: hex(0xe8e7e3),
    raise_3: hex(0xdddbd6),
    pop: hex(0xffffff),
    tile: hex(0xcfcdc7),
    bar: hex(0xaeaca5),
    line: hex(0xd6d4ce),
    deep: hex(0xf7f6f4),
    text: hex(0x1b1c1e),
    quiet: hex(0x5e5c57),
    faint: hex(0x73716b),
    code: hex(0x333438),
    needs_you: hex(0xb87503),
    running: hex(0x1b7a99),
    failed: hex(0xc4412a),
    added: hex(0x1c5fa8),
    removed: hex(0xa04e0c),
    added_row: hex(0xe2eefb),
    removed_row: hex(0xfbebdc),
    focus: hex(0x1b5e80),
};

const fn hex(value: u32) -> Rgba {
    Rgba {
        r: ((value >> 16) & 0xff) as f32 / 255.0,
        g: ((value >> 8) & 0xff) as f32 / 255.0,
        b: (value & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// Partway from one colour to another.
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

/// Fonts travel with the app, so it reads the same everywhere.
pub fn load_fonts(cx: &App) -> anyhow::Result<()> {
    let fonts: [&'static [u8]; 6] = [
        include_bytes!("../fonts/AtkinsonHyperlegibleNext-Regular.ttf"),
        include_bytes!("../fonts/AtkinsonHyperlegibleNext-Medium.ttf"),
        include_bytes!("../fonts/AtkinsonHyperlegibleNext-SemiBold.ttf"),
        include_bytes!("../fonts/AtkinsonHyperlegibleNext-Bold.ttf"),
        include_bytes!("../fonts/AtkinsonHyperlegibleMono-Regular.ttf"),
        include_bytes!("../fonts/AtkinsonHyperlegibleMono-SemiBold.ttf"),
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
    // The text fields come from the component library, which has colours of its own.
    let mode = if dark {
        component::ThemeMode::Dark
    } else {
        component::ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.font_family = SANS.into();
        theme.mono_font_family = MONO.into();
        // Fields are drawn at 7/8 of this.
        theme.font_size = px(15.5);
        theme.radius = px(6.);
        theme.radius_lg = px(10.);
        theme.focus_ring = false;
        let colors = &mut theme.colors;
        colors.background = look.ink.into();
        colors.foreground = look.text.into();
        colors.muted_foreground = look.faint.into();
        colors.border = look.line.into();
        colors.input = look.line.into();
        colors.caret = look.text.into();
        colors.ring = look.focus.into();
        let mut selection = look.running;
        selection.a = 0.35;
        colors.selection = selection.into();
        colors.popover = look.raise.into();
        colors.popover_foreground = look.text.into();
    });
}
