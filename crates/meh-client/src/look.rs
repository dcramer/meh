mod colour;
mod page_style;
mod palettes;
#[cfg(test)]
mod tests;
mod theme;

pub use colour::Colour;
use palettes::Grounds;
pub use palettes::Palette;
use serde::Serialize;
use std::sync::LazyLock;
pub use theme::Theme;

macro_rules! colours {
    ($($name:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
        pub struct Colours<C = Colour> {
            $(pub $name: C),*
        }

        impl Colours {
            pub fn each<C>(&self, to: impl Fn(Colour) -> C) -> Colours<C> {
                Colours { $($name: to(self.$name)),* }
            }
        }
    };
}

colours!(
    ink,
    rail,
    panel,
    hover,
    pick,
    raise,
    raise_2,
    raise_3,
    key,
    pop,
    bar,
    branch,
    line,
    underline,
    deep,
    text,
    thread,
    yours,
    quiet,
    faint,
    ring,
    code,
    needs_you,
    news,
    failed,
    added,
    removed,
    open,
    merged,
    added_row,
    added_word,
    added_text,
    removed_row,
    removed_word,
    removed_text,
    focus,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Engraved {
    pub ground: Colour,
    pub ink: Colour,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Syntax<C = Colour> {
    pub keyword: C,
    pub string: C,
    pub number: C,
    pub type_name: C,
    pub comment: C,
}

impl Syntax {
    pub fn each<C>(&self, to: impl Fn(Colour) -> C) -> Syntax<C> {
        Syntax {
            keyword: to(self.keyword),
            string: to(self.string),
            number: to(self.number),
            type_name: to(self.type_name),
            comment: to(self.comment),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub is_dark: bool,
    #[cfg_attr(test, ts(type = "Record<string, string>"))]
    pub colours: Colours,
    #[serde(skip)]
    pub terminal: [Colour; 16],
    #[serde(skip)]
    pub syntax: Syntax,
    #[serde(skip)]
    pub moon: Engraved,
    #[serde(skip)]
    pub sun: Engraved,
    #[serde(skip)]
    palette: &'static Palette,
}

struct Steps {
    rail: f64,
    deep: f64,
    panel: f64,
    pop: f64,
    raise: f64,
    raise_2: f64,
    raise_3: f64,
    line: f64,
    key: f64,
    underline: f64,
    branch: f64,
    bar: f64,
    ring: f64,
    faint: f64,
    quiet: f64,
    yours: f64,
    hover_on_rail: f64,
    pick_on_rail: f64,
    row: f64,
    word: f64,
    focus: f64,
    bright: f64,
}

const DARK: Steps = Steps {
    rail: -0.081,
    deep: -0.049,
    panel: 0.053,
    pop: 0.125,
    raise: 0.087,
    raise_2: 0.162,
    raise_3: 0.209,
    line: 0.193,
    key: 0.261,
    underline: 0.27,
    branch: 0.305,
    bar: 0.355,
    ring: 0.584,
    faint: 0.669,
    quiet: 0.713,
    yours: 0.812,
    hover_on_rail: 0.081,
    pick_on_rail: 0.2,
    row: 0.18,
    word: 0.34,
    focus: 0.516,
    bright: 0.3,
};
const LIGHT: Steps = Steps {
    rail: 0.085,
    deep: 0.034,
    panel: 0.046,
    pop: 0.12,
    raise: 0.065,
    raise_2: 0.16,
    raise_3: 0.205,
    line: 0.172,
    key: 0.245,
    underline: 0.285,
    branch: 0.359,
    bar: 0.331,
    ring: 0.587,
    faint: 0.697,
    quiet: 0.706,
    yours: 0.78,
    hover_on_rail: 0.042,
    pick_on_rail: 0.108,
    row: 0.15,
    word: 0.30,
    focus: 0.256,
    bright: 0.2,
};

const THREAD: f64 = 0.92;
const CODE: f64 = 0.865;
const ROW_TEXT: f64 = 0.45;

const WORDS: f64 = 4.5;
const MAIN_WORDS: f64 = 7.;
const WORDS_ON_CHOSEN: f64 = 4.;
const MARK: f64 = 3.;
const TOLD_APART: f64 = 1.05;
const SUNLIGHT: f64 = 0.8;

impl Look {
    pub fn of(theme: Theme, system_is_dark: bool) -> Self {
        static ALL: LazyLock<[[Look; 2]; Theme::ALL.len()]> = LazyLock::new(|| {
            Theme::ALL.map(|theme| {
                [false, true].map(|is_dark| {
                    let palette = palettes::of(theme, is_dark);
                    Look::on(palette.grounds, palette)
                })
            })
        });
        ALL[theme as usize][usize::from(system_is_dark)]
    }

    pub fn other_way_round(&self) -> Colours {
        let (ground, words) = (self.colours.text, self.colours.ink);
        let grounds = Grounds {
            page: ground,
            sidebar: ground,
            text: words,
        };
        Self::on(grounds, self.palette).colours
    }

    fn on(grounds: Grounds, palette: &'static Palette) -> Self {
        let Grounds {
            page: ink,
            sidebar,
            text: words_on_it,
        } = grounds;
        let is_dark = ink.is_dark();
        let steps = if is_dark { &DARK } else { &LIGHT };
        let most_raised = ink.towards(words_on_it, steps.raise_2);
        let text = words_on_it.readable(MAIN_WORDS, &[most_raised]);
        let step = |at| ink.towards(text, at);
        let rail = match sidebar.contrast(ink) >= TOLD_APART {
            true => sidebar,
            false => step(steps.rail).tinted_like(ink),
        };
        let tint = if is_dark { ink } else { rail };
        let ground = |at| step(at).tinted_like(tint);
        let on_rail = |at| rail.towards(text, at).tinted_like(rail);
        let pick = on_rail(steps.pick_on_rail);
        let (panel, raise, raise_2) = (
            ground(steps.panel),
            ground(steps.raise),
            ground(steps.raise_2),
        );
        let raise_3 = ground(steps.raise_3);
        let (grounds, chosen) = ([ink, rail, panel, raise, raise_2], [pick, raise_3]);
        let words = |at| {
            let words = step(at).readable(WORDS, &grounds);
            words.readable(WORDS_ON_CHOSEN, &chosen)
        };
        let mark = |colour: Colour| colour.readable(MARK, &[ink, rail]);
        let says = |colour: Colour| mark(colour).readable(WORDS, &[ink]);
        let counts = |colour: Colour| says(colour).readable(WORDS, &[raise]);
        let row = |colour: Colour| ink.towards(colour, steps.row);
        let word = |colour: Colour| {
            let mut mix = steps.word;
            let mut highlight = ink.towards(colour, mix);
            while text.contrast(highlight) < WORDS && mix > steps.row {
                mix = (mix - 0.02).max(steps.row);
                highlight = ink.towards(colour, mix);
            }
            highlight
        };
        let row_text = |colour: Colour| {
            let words = colour.towards(text, ROW_TEXT);
            words.readable(WORDS, &[row(colour)])
        };
        let (news, failed) = (says(palette.cyan), says(palette.red));
        let (added, removed) = (counts(palette.green), counts(palette.red));
        let (added_row, removed_row) = (row(added), row(removed));
        let diff_grounds = [ink, panel, added_row, removed_row];
        let syntax_colour = |colour: Colour| colour.readable(WORDS, &diff_grounds);
        let syntax = Syntax {
            keyword: syntax_colour(palette.magenta),
            string: syntax_colour(palette.yellow),
            number: syntax_colour(palette.cyan),
            type_name: syntax_colour(palette.blue),
            comment: step(steps.faint).readable(WORDS, &diff_grounds),
        };
        let (open, merged, blue) = (
            says(palette.green),
            says(palette.magenta),
            says(palette.blue),
        );
        let bright = |colour: Colour| colour.towards(text, steps.bright);
        let six = [failed, open, says(palette.yellow), blue, merged, news];
        let [red, green, yellow, blue, magenta, cyan] = six;
        let (white, grey) = (step(CODE), step(steps.ring).readable(MARK, &chosen));
        let (black, bright_white) = match is_dark {
            true => (raise, text),
            false => (text, step(CODE)),
        };
        let terminal_white = if is_dark { white } else { words(steps.quiet) };
        let (night, day) = if is_dark { (ink, text) } else { (text, ink) };
        Self {
            is_dark,
            colours: Colours {
                ink,
                rail,
                panel,
                hover: on_rail(steps.hover_on_rail),
                pick,
                raise,
                raise_2,
                raise_3,
                key: ground(steps.key),
                pop: ground(steps.pop),
                bar: ground(steps.bar),
                branch: ground(steps.branch),
                line: ground(steps.line),
                underline: ground(steps.underline),
                deep: ground(steps.deep),
                text,
                thread: step(THREAD),
                yours: words(steps.yours),
                quiet: words(steps.quiet),
                faint: words(steps.faint),
                ring: grey,
                code: white,
                needs_you: mark(palette.yellow),
                news,
                failed,
                added,
                removed,
                open,
                merged,
                added_row,
                added_word: word(added),
                added_text: row_text(added),
                removed_row,
                removed_word: word(removed),
                removed_text: row_text(removed),
                focus: news.towards(text, steps.focus),
            },
            terminal: [
                black,
                red,
                green,
                yellow,
                blue,
                magenta,
                cyan,
                terminal_white,
                grey,
                bright(red),
                bright(green),
                bright(yellow),
                bright(blue),
                bright(magenta),
                bright(cyan),
                bright_white,
            ],
            syntax,
            moon: Engraved {
                ground: night,
                ink: day,
            },
            sun: Engraved {
                ground: palette.yellow.as_light_as(SUNLIGHT),
                ink: night,
            },
            palette,
        }
    }
}
