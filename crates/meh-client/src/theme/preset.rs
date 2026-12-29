use super::palettes::{self, Palette};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    SentryDark,
    MehDark,
    GithubDark,
    OneDark,
    Dracula,
    TokyoNight,
    CatppuccinMocha,
    GruvboxDark,
    Nord,
    RosePine,
    SolarizedDark,
    AyuDark,
    SentryLight,
    MehLight,
    GithubLight,
    OneLight,
    CatppuccinLatte,
    RosePineDawn,
    GruvboxLight,
    SolarizedLight,
    AyuLight,
}

impl Theme {
    pub const ALL: [Self; 22] = [
        Self::System,
        Self::SentryDark,
        Self::MehDark,
        Self::GithubDark,
        Self::OneDark,
        Self::Dracula,
        Self::TokyoNight,
        Self::CatppuccinMocha,
        Self::GruvboxDark,
        Self::Nord,
        Self::RosePine,
        Self::SolarizedDark,
        Self::AyuDark,
        Self::SentryLight,
        Self::MehLight,
        Self::GithubLight,
        Self::OneLight,
        Self::CatppuccinLatte,
        Self::RosePineDawn,
        Self::GruvboxLight,
        Self::SolarizedLight,
        Self::AyuLight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::SentryDark => "Sentry Dark",
            Self::MehDark => "Meh Dark",
            Self::GithubDark => "GitHub Dark",
            Self::OneDark => "One Dark",
            Self::Dracula => "Dracula",
            Self::TokyoNight => "Tokyo Night",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::GruvboxDark => "Gruvbox Dark",
            Self::Nord => "Nord",
            Self::RosePine => "Rosé Pine",
            Self::SolarizedDark => "Solarized Dark",
            Self::AyuDark => "Ayu Dark",
            Self::SentryLight => "Sentry Light",
            Self::MehLight => "Meh Light",
            Self::GithubLight => "GitHub Light",
            Self::OneLight => "One Light",
            Self::CatppuccinLatte => "Catppuccin Latte",
            Self::RosePineDawn => "Rosé Pine Dawn",
            Self::GruvboxLight => "Gruvbox Light",
            Self::SolarizedLight => "Solarized Light",
            Self::AyuLight => "Ayu Light",
        }
    }

    pub fn palette(self) -> &'static Palette {
        palettes::of(self, true)
    }

    pub fn if_known<'de, D: Deserializer<'de>>(theme: D) -> Result<Option<Self>, D::Error> {
        let theme = Value::deserialize(theme)?;
        Ok(serde_json::from_value(theme).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemePalette;

    #[test]
    fn a_theme_from_a_newer_meh_is_no_theme() {
        let read = |theme: &str| Theme::if_known(serde_json::json!(theme)).unwrap();
        assert_eq!(read("dracula"), Some(Theme::Dracula));
        assert_eq!(read("from_the_future"), None);
    }

    #[test]
    fn dark_themes_come_before_light_ones() {
        let dark = Theme::ALL[1..]
            .iter()
            .map(|theme| ThemePalette::of(*theme, true).is_dark);
        assert!(dark.is_sorted_by_key(|is_dark| !is_dark));
    }

    #[test]
    fn every_theme_is_in_the_list_once() {
        let names = Theme::ALL.map(Theme::name);
        let once: std::collections::BTreeSet<_> = names.into_iter().collect();
        assert_eq!(once.len(), names.len());
    }
}
