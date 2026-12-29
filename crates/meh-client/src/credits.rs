mod licenses;

use crate::{
    harness::agent_icon,
    theme::{Colour, Palette, Theme, ThemePalette},
};
pub use licenses::{Group, LICENSES, Licenses, Package};
use meh_link::release::Channel;
use meh_proto::profile::Harness;
use serde::Serialize;

pub const LICENSE: &str = concat!("Open source, ", env!("CARGO_PKG_LICENSE"));
pub const HEADLINE: [&str; 2] = ["Mostly other", "people's work"];
pub const THANKS: &str = "meh is a thin layer on top. Thank you.";
pub const ALL_LICENSES: &str = "And every package, with its license";

const MAKERS: [&str; 3] = ["Anthropic", "OpenAI", "Google"];

pub fn changelog(of: Channel) -> &'static str {
    match of {
        Channel::Stable => "https://github.com/dcramer/meh/releases?q=prerelease%3Afalse",
        Channel::Nightly | Channel::Dev => "https://github.com/dcramer/meh/releases",
    }
}

#[derive(Debug, Serialize)]
pub struct Star {
    pub icon: String,
    pub name: &'static str,
    pub by: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Crew {
    pub job: &'static str,
    pub projects: &'static [&'static str],
    pub by: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Shirt {
    pub name: &'static str,
    pub by: &'static str,
    pub cloth: Vec<Cloth>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cloth {
    pub path: &'static str,
    pub width: Option<f32>,
    pub colour: Colour,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
    pub rail: f32,
}

#[derive(Debug, Serialize)]
pub struct Face {
    pub name: &'static str,
    pub by: &'static str,
    pub is_slab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Columns {
    pub from: u16,
    pub crew: u16,
    pub wardrobe: u16,
}

#[derive(Debug, Serialize)]
pub struct Credits {
    pub headline: [&'static str; 2],
    pub thanks: &'static str,
    pub starring: Vec<Star>,
    pub crew: &'static [Crew],
    pub wardrobe: Vec<Shirt>,
    pub shirt: Size,
    pub rail: Colour,
    pub lettering: &'static [Face],
    pub all_licenses: &'static str,
    pub columns: &'static [Columns],
}

const fn columns(from: u16, crew: u16, wardrobe: u16) -> Columns {
    Columns {
        from,
        crew,
        wardrobe,
    }
}

pub const COLUMNS: [Columns; 4] = [
    columns(0, 2, 3),
    columns(384, 2, 4),
    columns(496, 4, 4),
    columns(552, 4, 6),
];

impl Columns {
    pub fn within(width: f32) -> Self {
        let fits = |columns: &&Self| f32::from(columns.from) <= width;
        COLUMNS.iter().rfind(fits).copied().unwrap_or(COLUMNS[0])
    }
}

const fn crew(job: &'static str, projects: &'static [&'static str], by: &'static str) -> Crew {
    Crew { job, projects, by }
}

const CREW: [Crew; 12] = [
    crew("Android", &["Jetpack Compose"], "Google"),
    crew("Web view", &["wry"], "Tauri"),
    crew("Terminal", &["alacritty_terminal"], "Alacritty"),
    crew("Storage", &["SQLite"], "D. Richard Hipp & team"),
    crew("Windows", &["GPUI", "gpui-component"], "Zed, Longbridge"),
    crew("Networking", &["Tokio", "reqwest"], "Tokio, Sean McArthur"),
    crew("Encryption", &["rustls", "AWS-LC"], "rustls, Amazon"),
    crew("Pairing", &["RustCrypto", "dalek"], "Their contributors"),
    crew("Diagnostics", &["Sentry", "OpenTelemetry"], "Sentry, CNCF"),
    crew(
        "Speech",
        &["transcribe.cpp", "FluidAudio"],
        "Handy, Fluid Inference",
    ),
    crew(
        "Speech models",
        &["Parakeet Ultra", "Nemotron"],
        "Moondream, NVIDIA",
    ),
    crew("Tools", &["MCP SDK", "Node.js"], "MCP, OpenJS"),
];

const LETTERING: [Face; 2] = [
    Face {
        name: "Geist",
        by: "Vercel",
        is_slab: false,
    },
    Face {
        name: "Besley",
        by: "Owen Earl",
        is_slab: true,
    },
];

struct Garment {
    theme: Theme,
    name: &'static str,
    by: &'static str,
    is_pink: bool,
}

const fn red(theme: Theme, name: &'static str, by: &'static str) -> Garment {
    let is_pink = false;
    Garment {
        theme,
        name,
        by,
        is_pink,
    }
}

const fn pink(theme: Theme, name: &'static str, by: &'static str) -> Garment {
    let is_pink = true;
    Garment {
        theme,
        name,
        by,
        is_pink,
    }
}

const WARDROBE: [Garment; 12] = [
    red(Theme::GithubDark, "GitHub", ""),
    pink(Theme::OneDark, "One Dark", "Binaryify"),
    red(Theme::OneLight, "One Light", "Mahmoud Ali"),
    pink(Theme::Dracula, "Dracula", ""),
    red(Theme::TokyoNight, "Tokyo Night", "Enkia"),
    pink(Theme::CatppuccinMocha, "Catppuccin", ""),
    red(Theme::GruvboxDark, "Gruvbox", "Pavel Pertsev"),
    red(Theme::Nord, "Nord", "Sven Greb"),
    red(Theme::RosePine, "Rosé Pine", ""),
    red(Theme::SolarizedDark, "Solarized", "E. Schoonover"),
    red(Theme::AyuDark, "Ayu", "Ike Kurghinyan"),
    pink(Theme::SentryDark, "Sentry", ""),
];

pub const SHIRT: Size = Size {
    width: 80.,
    height: 82.,
    rail: 4.,
};
const HOOK: &str = "M 36 6 C 36 3.8 37.8 2 40 2 C 42.2 2 44 3.8 44 6 C 44 9 40 9.5 40 13";
const HANGER: &str = "M 27 19 L 40 13 L 53 19";
const NECK: &str = "M 30 17 Q 40 15 50 17 Q 40 27 30 17 Z";
const BODY: &str = "M 30 17 C 22 18.5 16 21 12.5 26 L 6.5 38.5 Q 6 39.8 7.3 40.4 L 16.5 44.5 \
                    Q 17.7 45 18.4 43.8 L 22 37.5 L 22 76.5 Q 22 78 23.5 78.2 Q 40 80 56.5 78.2 \
                    Q 58 78 58 76.5 L 58 37.5 L 61.6 43.8 Q 62.3 45 63.5 44.5 L 72.7 40.4 \
                    Q 74 39.8 73.5 38.5 L 67.5 26 C 64 21 58 18.5 50 17 Q 40 27 30 17 Z";
const STRIPES: [&str; 3] = [
    "M 22 40 L 58 40 L 58 44 L 22 44 Z",
    "M 22 46 L 58 46 L 58 50 L 22 50 Z",
    "M 22 52 L 58 52 L 58 56 L 22 56 Z",
];
const COLLAR: &str = "M 30.5 17.3 Q 40 27 49.5 17.3";
const NEEDS_NO_SEAM: f64 = 3.;

impl Garment {
    fn shirt(&self, seen_in: &ThemePalette) -> Shirt {
        let its: &Palette = self.theme.palette();
        let (page, quiet) = (seen_in.colours.ink, seen_in.colours.quiet);
        let line = |path, width, colour| Cloth {
            path,
            width: Some(width),
            colour,
        };
        let fill = |path, colour| Cloth {
            path,
            width: None,
            colour,
        };
        let body = its.grounds.page;
        let second = if self.is_pink { its.magenta } else { its.red };
        let mut cloth = vec![
            fill(NECK, its.grounds.sidebar),
            line(HOOK, 1.5, quiet),
            line(HANGER, 1.5, quiet),
            fill(BODY, body),
        ];
        let colours = [its.blue, second, its.green];
        cloth.extend(std::iter::zip(STRIPES, colours).map(|(path, colour)| fill(path, colour)));
        if body.contrast(page) < NEEDS_NO_SEAM {
            cloth.push(line(BODY, 1.25, page.towards(quiet, 0.7)));
        }
        cloth.push(line(COLLAR, 2.5, its.yellow));
        Shirt {
            name: self.name,
            by: self.by,
            cloth,
        }
    }
}

pub fn credits(seen_in: &ThemePalette) -> Credits {
    let stars = Harness::IN_MEH.into_iter().zip(MAKERS);
    let stars = stars.map(|(harness, by)| Star {
        icon: agent_icon(harness),
        name: harness.name(),
        by,
    });
    Credits {
        headline: HEADLINE,
        thanks: THANKS,
        starring: stars.collect(),
        crew: &CREW,
        wardrobe: WARDROBE.iter().map(|it| it.shirt(seen_in)).collect(),
        shirt: SHIRT,
        rail: seen_in.colours.ink.towards(seen_in.colours.quiet, 0.6),
        lettering: &LETTERING,
        all_licenses: ALL_LICENSES,
        columns: &COLUMNS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::shown;
    use meh_link::shared::State;

    #[test]
    fn only_thanks_projects_that_are_in_meh() {
        let package = |project: &str| match project {
            "Jetpack Compose" => "androidx.compose.ui:ui",
            "GPUI" => "gpui",
            "Tokio" => "tokio",
            "AWS-LC" => "aws-lc-rs",
            "RustCrypto" => "sha2",
            "dalek" => "ed25519-dalek",
            "Sentry" => "sentry",
            "OpenTelemetry" => "@opentelemetry/api",
            "transcribe.cpp" => "transcribe-cpp",
            "Nemotron" => "Nemotron Labs Unified ASR",
            "MCP SDK" => "@modelcontextprotocol/sdk",
            its_own => its_own.to_owned().leak(),
        };
        for project in CREW.iter().flat_map(|crew| crew.projects) {
            let package = package(project);
            let is_in_meh = LICENSES.packages.iter().any(|it| it.name == package);
            assert!(is_in_meh, "{project} isn't in meh any more");
        }
    }

    #[test]
    fn every_theme_somebody_else_made_hangs_in_the_wardrobe() {
        let family = |theme: Theme| theme.name().split(' ').next().unwrap();
        let hangs: Vec<_> = WARDROBE.iter().map(|it| family(it.theme)).collect();
        for theme in Theme::ALL {
            let is_ours = matches!(theme, Theme::System | Theme::MehDark | Theme::MehLight);
            assert!(is_ours || hangs.contains(&family(theme)), "{theme:?}");
        }
        let licensed = LICENSES.packages.iter();
        let licensed: Vec<_> = licensed.filter(|it| it.name.ends_with(" theme")).collect();
        assert_eq!(licensed.len(), WARDROBE.len());
        for Garment { name, .. } in WARDROBE {
            assert!(licensed.iter().any(|it| it.name.contains(name)), "{name}");
        }
    }

    #[test]
    fn a_shirt_is_seen_on_any_page() {
        for theme in Theme::ALL {
            let look = ThemePalette::of(theme, true);
            for shirt in credits(&look).wardrobe {
                let has_seam = shirt
                    .cloth
                    .iter()
                    .any(|it| it.path == BODY && it.width.is_some());
                let body = shirt.cloth.iter().find(|it| it.path == BODY).unwrap();
                let stands_out = body.colour.contrast(look.colours.ink) >= NEEDS_NO_SEAM;
                assert_eq!(has_seam, !stands_out, "{} in {theme:?}", shirt.name);
            }
        }
    }

    #[test]
    fn a_row_of_the_crew_is_as_high_all_along() {
        for columns in COLUMNS {
            for row in CREW.chunks(columns.crew.into()) {
                let projects = row[0].projects.len();
                assert!(row.iter().all(|it| it.projects.len() == projects));
            }
        }
    }

    #[test]
    fn a_wider_page_has_more_in_a_row() {
        let within = |width| {
            let columns = Columns::within(width);
            (columns.crew, columns.wardrobe)
        };
        assert_eq!(within(288.), (2, 3));
        assert_eq!(within(383.9), (2, 3));
        assert_eq!(within(496.), (4, 4));
        assert_eq!(within(600.), (4, 6));
    }

    #[test]
    fn says_who_makes_each_star() {
        let starring = credits(&ThemePalette::of(Theme::MehDark, true)).starring;
        let by: Vec<_> = starring.iter().map(|star| star.by).collect();
        let makers = Harness::IN_MEH.map(|of| shown(&State::default(), of).maker);
        assert_eq!(by, makers);
    }
}
