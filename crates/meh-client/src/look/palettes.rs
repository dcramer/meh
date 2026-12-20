use super::{Colour, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grounds {
    pub page: Colour,
    pub sidebar: Colour,
    pub text: Colour,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Palette {
    pub grounds: Grounds,
    pub red: Colour,
    pub green: Colour,
    pub yellow: Colour,
    pub blue: Colour,
    pub magenta: Colour,
    pub cyan: Colour,
}

const fn palette(grounds: [u32; 2], text: u32, colours: [u32; 6]) -> Palette {
    let [page, sidebar] = grounds;
    let [red, green, yellow, blue, magenta, cyan] = colours;
    Palette {
        grounds: Grounds {
            page: Colour(page),
            sidebar: Colour(sidebar),
            text: Colour(text),
        },
        red: Colour(red),
        green: Colour(green),
        yellow: Colour(yellow),
        blue: Colour(blue),
        magenta: Colour(magenta),
        cyan: Colour(cyan),
    }
}

static MEH_DARK: Palette = palette(
    [0x191a1d, 0x0c0d0e],
    0xf1efeb,
    [0xef7b62, 0x7fc08a, 0xf0b341, 0x7fb2ee, 0xb69cf2, 0x7cc4dc],
);
static MEH_LIGHT: Palette = palette(
    [0xffffff, 0xebe9e5],
    0x1b1c1e,
    [0xc4412a, 0x1f7a3f, 0xb87503, 0x1c5fa8, 0x7446c2, 0x1b7a99],
);
static GITHUB_DARK: Palette = palette(
    [0x0d1117, 0x010409],
    0xe6edf3,
    [0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf],
);
static GITHUB_LIGHT: Palette = palette(
    [0xffffff, 0xf6f8fa],
    0x1f2328,
    [0xcf222e, 0x116329, 0x9a6700, 0x0969da, 0x8250df, 0x1b7c83],
);
static ONE_DARK: Palette = palette(
    [0x282c34, 0x21252b],
    0xabb2bf,
    [0xe05561, 0x8cc265, 0xd18f52, 0x4aa5f0, 0xc162de, 0x42b3c2],
);
static ONE_LIGHT: Palette = palette(
    [0xfafafa, 0xeaeaeb],
    0x383a42,
    [0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc],
);
static DRACULA: Palette = palette(
    [0x282a36, 0x21222c],
    0xf8f8f2,
    [0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd],
);
static TOKYO_NIGHT: Palette = palette(
    [0x1a1b26, 0x16161e],
    0xa9b1d6,
    [0xf7768e, 0x73daca, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff],
);
static CATPPUCCIN_MOCHA: Palette = palette(
    [0x1e1e2e, 0x181825],
    0xcdd6f4,
    [0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5],
);
static CATPPUCCIN_LATTE: Palette = palette(
    [0xeff1f5, 0xe6e9ef],
    0x4c4f69,
    [0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299],
);
static GRUVBOX_DARK: Palette = palette(
    [0x282828, 0x282828],
    0xebdbb2,
    [0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a],
);
static GRUVBOX_LIGHT: Palette = palette(
    [0xfbf1c7, 0xfbf1c7],
    0x3c3836,
    [0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a],
);
static NORD: Palette = palette(
    [0x2e3440, 0x2e3440],
    0xd8dee9,
    [0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0],
);
static ROSE_PINE: Palette = palette(
    [0x191724, 0x191724],
    0xe0def4,
    [0xeb6f92, 0x31748f, 0xf6c177, 0x9ccfd8, 0xc4a7e7, 0x9ccfd8],
);
static ROSE_PINE_DAWN: Palette = palette(
    [0xfaf4ed, 0xfaf4ed],
    0x575279,
    [0xb4637a, 0x286983, 0xea9d34, 0x56949f, 0x907aa9, 0x56949f],
);
static SOLARIZED_DARK: Palette = palette(
    [0x002b36, 0x00212b],
    0x839496,
    [0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198],
);
static SOLARIZED_LIGHT: Palette = palette(
    [0xfdf6e3, 0xeee8d5],
    0x657b83,
    [0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198],
);
static AYU_DARK: Palette = palette(
    [0x10141c, 0x0d1017],
    0xbfbdb6,
    [0xf06b73, 0x70bf56, 0xfdb04c, 0x4fbfff, 0xd0a1ff, 0x93e2c8],
);
static AYU_LIGHT: Palette = palette(
    [0xfcfcfc, 0xf8f9fa],
    0x5c6166,
    [0xf06b6c, 0x6cbf43, 0xe7a100, 0x21a1e2, 0xa176cb, 0x4abc96],
);
static SENTRY_DARK: Palette = palette(
    [0x181225, 0x181225],
    0xf9f8f9,
    [0xfe4144, 0x92dd00, 0xfdb81b, 0x9e86ff, 0xff45a8, 0x3edcff],
);
static SENTRY_LIGHT: Palette = palette(
    [0xffffff, 0xf6f6f8],
    0x181225,
    [0xfe4144, 0x008900, 0xee8019, 0x7553ff, 0xa737b4, 0x226dfc],
);

pub fn of(theme: Theme, system_is_dark: bool) -> &'static Palette {
    match theme {
        Theme::System if system_is_dark => &MEH_DARK,
        Theme::System | Theme::MehLight => &MEH_LIGHT,
        Theme::MehDark => &MEH_DARK,
        Theme::GithubDark => &GITHUB_DARK,
        Theme::GithubLight => &GITHUB_LIGHT,
        Theme::OneDark => &ONE_DARK,
        Theme::OneLight => &ONE_LIGHT,
        Theme::Dracula => &DRACULA,
        Theme::TokyoNight => &TOKYO_NIGHT,
        Theme::CatppuccinMocha => &CATPPUCCIN_MOCHA,
        Theme::CatppuccinLatte => &CATPPUCCIN_LATTE,
        Theme::GruvboxDark => &GRUVBOX_DARK,
        Theme::GruvboxLight => &GRUVBOX_LIGHT,
        Theme::Nord => &NORD,
        Theme::RosePine => &ROSE_PINE,
        Theme::SolarizedDark => &SOLARIZED_DARK,
        Theme::AyuDark => &AYU_DARK,
        Theme::RosePineDawn => &ROSE_PINE_DAWN,
        Theme::SolarizedLight => &SOLARIZED_LIGHT,
        Theme::AyuLight => &AYU_LIGHT,
        Theme::SentryDark => &SENTRY_DARK,
        Theme::SentryLight => &SENTRY_LIGHT,
    }
}
