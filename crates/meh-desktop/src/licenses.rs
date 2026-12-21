use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Rust,
    Npm,
    Swift,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub license: String,
    pub kind: Kind,
    pub installed_by_meh: bool,
    #[serde(default)]
    pub standard_text: bool,
    pub by: Option<String>,
    texts: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Licenses {
    pub packages: Vec<Package>,
    texts: BTreeMap<String, String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub in_meh: Vec<usize>,
    pub installed_by_meh: Vec<usize>,
}

impl Licenses {
    pub fn read(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }

    pub fn texts<'a>(&'a self, package: &'a Package) -> impl Iterator<Item = &'a str> {
        let text = |id| self.texts.get(id).map(String::as_str);
        package.texts.iter().filter_map(text)
    }

    pub fn count(&self, kind: Kind) -> usize {
        let is = |package: &&Package| package.kind == kind;
        self.packages.iter().filter(is).count()
    }

    pub fn search(&self, typed: &str) -> Found {
        let typed = typed.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&typed);
        let mut found = Found::default();
        for (at, package) in self.packages.iter().enumerate() {
            if has(&package.name) || has(&package.license) {
                if package.installed_by_meh {
                    found.installed_by_meh.push(at);
                } else {
                    found.in_meh.push(at);
                }
            }
        }
        found
    }
}

pub fn without_centering(text: &str) -> String {
    const CENTERED_FROM: usize = 12;
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let lines = || text.trim_matches('\n').lines();
    let filled = lines().filter(|line| !line.trim().is_empty());
    let everywhere = filled.map(indent).min().unwrap_or(0);
    let mut shown = vec![];
    for line in lines() {
        let line = match indent(line) {
            wide if wide >= CENTERED_FROM => line.trim_start(),
            _ => line.get(everywhere..).unwrap_or_default(),
        };
        shown.push(line.trim_end());
    }
    shown.join("\n")
}

pub struct Credit {
    pub name: &'static str,
    pub by: &'static str,
    pub does: &'static str,
    pub license: &'static str,
    pub packages: &'static [&'static str],
}

pub const BUILT_ON: [Credit; 10] = [
    Credit {
        name: "GPUI and gpui-component",
        by: "Zed Industries, Longbridge",
        does: "The window, sidebar, composer and panels.",
        license: "Apache-2.0",
        packages: &["gpui", "gpui-component"],
    },
    Credit {
        name: "wry",
        by: "Tauri",
        does: "The system web view the conversation draws in.",
        license: "Apache-2.0 or MIT",
        packages: &["wry"],
    },
    Credit {
        name: "Tokio, axum and reqwest",
        by: "Tokio contributors, Sean McArthur",
        does: "Everything mehd and the app do at once, and the gateway's server.",
        license: "MIT, Apache-2.0",
        packages: &["tokio", "axum", "reqwest"],
    },
    Credit {
        name: "rustls and AWS-LC",
        by: "rustls, Amazon",
        does: "Every HTTPS link between your devices.",
        license: "Apache-2.0, ISC",
        packages: &["rustls", "aws-lc-rs"],
    },
    Credit {
        name: "transcribe.cpp and ggml",
        by: "The transcribe.cpp and ggml authors",
        does: "Speech to text.",
        license: "MIT",
        packages: &["transcribe-cpp"],
    },
    Credit {
        name: "FluidAudio",
        by: "Fluid Inference",
        does: "Speech to text on the iPhone's Neural Engine.",
        license: "Apache-2.0, BSD",
        packages: &["FluidAudio"],
    },
    Credit {
        name: "SQLite",
        by: "D. Richard Hipp and team",
        does: "Shared settings and every thread's log.",
        license: "Public domain",
        packages: &["libsqlite3-sys"],
    },
    Credit {
        name: "alacritty_terminal",
        by: "Alacritty",
        does: "The terminal panel.",
        license: "Apache-2.0",
        packages: &["alacritty_terminal"],
    },
    Credit {
        name: "RustCrypto and dalek",
        by: "RustCrypto and dalek-cryptography contributors",
        does: "Pairing codes and device keys: SPAKE2, Ed25519.",
        license: "MIT, Apache-2.0, BSD",
        packages: &["spake2", "sha2", "ed25519-dalek"],
    },
    Credit {
        name: "Sentry and OpenTelemetry",
        by: "Sentry, CNCF",
        does: "Diagnostics, when you turn them on.",
        license: "MIT, Apache-2.0",
        packages: &["sentry"],
    },
];

pub const DOWNLOADED: [Credit; 3] = [
    Credit {
        name: "Parakeet Ultra",
        by: "Moondream, from NVIDIA's Parakeet v3",
        does: "Speech to text, when you pick it.",
        license: "CC-BY-4.0",
        packages: &[],
    },
    Credit {
        name: "Nemotron Labs Unified ASR",
        by: "NVIDIA",
        does: "Speech to text, when you pick it.",
        license: "OpenMDW-1.1",
        packages: &[],
    },
    Credit {
        name: "Nemotron Labs Unified ASR for Core ML",
        by: "Fluid Inference, from NVIDIA's",
        does: "Speech to text on an iPhone, when you pick it.",
        license: "OpenMDW-1.1",
        packages: &[],
    },
];

pub const TYPE: [Credit; 2] = [
    Credit {
        name: "Geist and Geist Mono",
        by: "Vercel",
        does: "Every word in meh.",
        license: "OFL-1.1",
        packages: &["@fontsource/geist-sans", "@fontsource/geist-mono"],
    },
    Credit {
        name: "Besley",
        by: "Owen Earl",
        does: "The welcome screen.",
        license: "OFL-1.1",
        packages: &["@fontsource/besley"],
    },
];

const fn theme(name: &'static str, by: &'static str, does: &'static str) -> Credit {
    Credit {
        name,
        by,
        does,
        license: "MIT",
        packages: &[],
    }
}

pub const THEMES: [Credit; 12] = [
    theme("GitHub", "GitHub", "GitHub Dark and Light."),
    theme("One Dark Pro", "Binaryify", "One Dark."),
    theme("Atom One Light", "Mahmoud Ali", "One Light."),
    theme("Dracula", "Dracula Theme", "Dracula."),
    theme("Tokyo Night", "Enkia", "Tokyo Night."),
    theme("Catppuccin", "Catppuccin", "Catppuccin Mocha and Latte."),
    theme("Gruvbox", "Pavel Pertsev, JD", "Gruvbox Dark and Light."),
    theme("Nord", "Sven Greb", "Nord."),
    theme("Rosé Pine", "Rosé Pine", "Rosé Pine and Rosé Pine Dawn."),
    theme("Solarized", "Ethan Schoonover", "Solarized Dark and Light."),
    theme("Ayu", "Ike Kurghinyan", "Ayu Dark and Light."),
    theme("Sentinel", "Sentry", "Sentry Dark and Light."),
];

pub const INSTALLED: [Credit; 6] = [
    Credit {
        name: "Node.js",
        by: "OpenJS Foundation",
        does: "Runs the Claude sidecar.",
        license: "MIT",
        packages: &[],
    },
    Credit {
        name: "Claude Code",
        by: "Anthropic",
        does: "An agent meh runs. Not open source.",
        license: "Anthropic's terms",
        packages: &[],
    },
    Credit {
        name: "Codex",
        by: "OpenAI",
        does: "An agent meh runs.",
        license: "Apache-2.0",
        packages: &["@openai/codex"],
    },
    Credit {
        name: "Antigravity",
        by: "Google",
        does: "An agent meh runs. Not open source.",
        license: "Google's terms",
        packages: &[],
    },
    Credit {
        name: "Claude Agent SDK",
        by: "Anthropic",
        does: "How meh talks to Claude Code. Not open source.",
        license: "Anthropic's terms",
        packages: &["@anthropic-ai/claude-agent-sdk"],
    },
    Credit {
        name: "MCP TypeScript SDK",
        by: "Model Context Protocol",
        does: "meh's tools, for Claude.",
        license: "MIT",
        packages: &["@modelcontextprotocol/sdk"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped() -> Licenses {
        Licenses::read(include_str!("../../meh-app/assets/licenses.json")).unwrap()
    }

    #[test]
    fn every_package_has_its_whole_license() {
        let all = shipped();
        assert!(all.count(Kind::Rust) > 0 && all.count(Kind::Npm) > 0);
        for package in &all.packages {
            let texts: Vec<_> = all.texts(package).collect();
            assert!(
                !texts.is_empty() && texts.len() == package.texts.len(),
                "{} has no text",
                package.name
            );
        }
    }

    #[test]
    fn only_thanks_projects_that_are_in_meh() {
        let all = shipped();
        let has = |name: &str, installed| {
            let mut packages = all.packages.iter();
            packages.any(|package| package.name == name && package.installed_by_meh == installed)
        };
        for credit in BUILT_ON.iter().chain(&TYPE) {
            for name in credit.packages {
                assert!(has(name, false), "{name} isn't in meh any more");
            }
        }
        for name in INSTALLED.iter().flat_map(|credit| credit.packages) {
            assert!(has(name, true), "meh doesn't install {name} any more");
        }
    }

    #[test]
    fn a_centered_title_starts_at_the_edge_and_a_list_keeps_its_shape() {
        let text = "\n                    Apache License\n\n   1. Terms\n\n      (a) and\n";
        assert_eq!(
            without_centering(text),
            "Apache License\n\n1. Terms\n\n   (a) and"
        );
    }

    #[test]
    fn finds_packages_by_name_or_license_and_keeps_what_is_installed_apart() {
        let all = Licenses::read(
            r#"{"packages": [
                {"name": "axum", "version": "1", "license": "MIT", "kind": "rust", "installed_by_meh": false, "texts": ["a"]},
                {"name": "ring", "version": "1", "license": "ISC", "kind": "rust", "installed_by_meh": false, "texts": ["a"]},
                {"name": "zod", "version": "4", "license": "MIT", "kind": "npm", "installed_by_meh": true, "texts": ["a"]}
            ], "texts": {"a": "Do what you like."}}"#,
        )
        .unwrap();
        let found = |typed: &str| {
            let found = all.search(typed);
            (found.in_meh, found.installed_by_meh)
        };
        assert_eq!(found(""), (vec![0, 1], vec![2]));
        assert_eq!(found(" AXUM "), (vec![0], vec![]));
        assert_eq!(found("mit"), (vec![0], vec![2]));
        assert_eq!(found("gpl"), (vec![], vec![]));
    }
}
