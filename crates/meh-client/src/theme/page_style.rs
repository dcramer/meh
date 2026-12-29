use super::ThemePalette;
use meh_link::document::Style;
use meh_proto::ui::html_page::Theme;

const FONT: &str = "\"Geist\", system-ui, sans-serif";
const MONO: &str = "\"Geist Mono\", ui-monospace, monospace";

impl ThemePalette {
    pub fn for_panel_page(&self) -> Self {
        let mut look = *self;
        look.colours.ink = self.colours.panel;
        look.colours.raise = self.colours.ink;
        look
    }

    pub fn page_theme(&self) -> Theme {
        match self.is_dark {
            true => Theme::Dark,
            false => Theme::Light,
        }
    }

    pub fn page_style(&self) -> Style {
        let its = &self.colours;
        let [_, red, green, yellow, blue, magenta, cyan, ..] = self.terminal;
        let colours = [
            ("background", its.ink),
            ("raised", its.raise),
            ("raised-more", its.raise_2),
            ("line", its.branch),
            ("text", its.text),
            ("quiet", its.quiet),
            ("focus", its.focus),
            ("needs-you", its.needs_you),
            ("failed", its.failed),
            ("news", its.news),
            ("added", its.added),
            ("removed", its.removed),
            ("red", red),
            ("green", green),
            ("yellow", yellow),
            ("blue", blue),
            ("magenta", magenta),
            ("cyan", cyan),
        ];
        let colours = colours.map(|(name, colour)| (name, colour.to_string()));
        let fonts = [("font", FONT), ("mono", MONO)].map(|(name, its)| (name, its.to_owned()));
        let all = colours.into_iter().chain(fonts);
        all.map(|(name, its)| (format!("--meh-{name}"), its))
            .collect()
    }
}
