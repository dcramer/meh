use flate2::read::GzDecoder;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

pub static LICENSES: LazyLock<Licenses> = LazyLock::new(|| {
    let packed = include_bytes!(concat!(env!("OUT_DIR"), "/licenses.gz"));
    let read = serde_json::from_reader(GzDecoder::new(&packed[..]));
    read.expect("build.rs packs a list that can be read")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Rust,
    Npm,
    Swift,
    Android,
    Theme,
    Bundled,
    Download,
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
    pub read_at: Option<String>,
    texts: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Licenses {
    pub packages: Vec<Package>,
    texts: BTreeMap<String, String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    pub name: &'static str,
    pub packages: Vec<usize>,
}

impl Package {
    pub fn note(&self) -> Option<String> {
        let by = self.by.as_ref();
        if self.kind == Kind::Download {
            let by = by.map(|by| format!("It's by {by}. ")).unwrap_or_default();
            let at = self.read_at.as_ref();
            let at = at
                .map(|at| format!(" Read its license at {at}."))
                .unwrap_or_default();
            return Some(format!(
                "{by}It isn't part of meh, which downloads it once you need it.{at}"
            ));
        }
        let by = by.map(|by| format!(" It's by {by}.")).unwrap_or_default();
        let text = "This is the standard text of its license.";
        self.standard_text.then(|| format!("{text}{by}"))
    }
}

impl Licenses {
    pub fn texts(&self, package: &Package) -> impl Iterator<Item = String> {
        let text = |id| self.texts.get(id).map(|text| to_read(text));
        package.texts.iter().filter_map(text)
    }

    pub fn search(&self, typed: &str) -> Vec<Group> {
        let typed = typed.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&typed);
        let found = |installed: bool| {
            let packages = self.packages.iter().enumerate();
            let found = packages.filter(|(_, package)| {
                package.installed_by_meh == installed
                    && (has(&package.name) || has(&package.license))
            });
            found.map(|(at, _)| at).collect()
        };
        let mut groups = vec![
            Group {
                name: "In the apps and mehd",
                packages: found(false),
            },
            Group {
                name: "Installed by meh",
                packages: found(true),
            },
        ];
        groups.retain(|group| !group.packages.is_empty());
        groups
    }
}

fn to_read(text: &str) -> String {
    const CENTERED_FROM: usize = 12;
    const FULL_LINE: usize = 55;
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let lines = || text.trim_matches('\n').lines();
    let filled = lines().filter(|line| !line.trim().is_empty());
    let everywhere = filled.map(indent).min().unwrap_or(0);
    let mut shown: Vec<String> = vec![];
    let mut goes_on = false;
    for line in lines() {
        let is_centered = indent(line) >= CENTERED_FROM;
        let line = match is_centered {
            true => line.trim_start(),
            false => line.get(everywhere..).unwrap_or_default(),
        };
        let line = line.trim_end();
        let words = line.trim_start();
        let begins = words.chars().next();
        let is_words = begins.is_some_and(|c| c.is_alphanumeric() || "\"'(".contains(c));
        match shown.last_mut() {
            Some(last) if goes_on && !is_centered && is_words && !starts_an_item(words) => {
                last.push(' ');
                last.push_str(words);
            }
            _ => shown.push(line.to_owned()),
        }
        goes_on = !is_centered && line.len() >= FULL_LINE;
    }
    shown.join("\n")
}

fn starts_an_item(words: &str) -> bool {
    let first = words.split(' ').next().unwrap_or_default();
    let label = first.trim_matches(['(', ')', '.']);
    let is_short = label.len() <= 3 && label.chars().all(|c| c.is_ascii_alphanumeric());
    first.starts_with("Copyright") || (is_short && first.ends_with([')', '.']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_in_meh_has_its_whole_license() {
        for package in &LICENSES.packages {
            let texts = LICENSES.texts(package).count();
            let is_whole = texts == package.texts.len();
            let is_elsewhere = package.kind == Kind::Download && package.read_at.is_some();
            assert!(is_whole && (texts > 0 || is_elsewhere), "{}", package.name);
        }
        for kind in [Kind::Rust, Kind::Npm, Kind::Swift, Kind::Android] {
            assert!(LICENSES.packages.iter().any(|package| package.kind == kind));
        }
    }

    #[test]
    fn a_license_reads_as_paragraphs_and_a_list_keeps_its_shape() {
        let text = "
                    Apache License

   1. Permission is granted to anybody who wants to use this software
   for whatever they like.

      (a) and to anybody else who comes along later, whoever that is,
      (b) but not to a goose
";
        let read = "Apache License

1. Permission is granted to anybody who wants to use this software for whatever they like.

   (a) and to anybody else who comes along later, whoever that is,
   (b) but not to a goose";
        assert_eq!(to_read(text), read);
    }

    #[test]
    fn finds_packages_by_name_or_license_and_keeps_what_is_installed_apart() {
        let all: Licenses = serde_json::from_str(
            r#"{"packages": [
                {"name": "axum", "version": "1", "license": "MIT", "kind": "rust", "installed_by_meh": false, "texts": ["a"]},
                {"name": "ring", "version": "1", "license": "ISC", "kind": "rust", "installed_by_meh": false, "texts": ["a"]},
                {"name": "zod", "version": "4", "license": "MIT", "kind": "npm", "installed_by_meh": true, "texts": ["a"]}
            ], "texts": {"a": "Do what you like."}}"#,
        )
        .unwrap();
        let found = |typed: &str| -> Vec<Vec<usize>> {
            let groups = all.search(typed).into_iter();
            groups.map(|group| group.packages).collect()
        };
        assert_eq!(found(""), [vec![0, 1], vec![2]]);
        assert_eq!(found(" AXUM "), [vec![0]]);
        assert_eq!(found("mit"), [vec![0], vec![2]]);
        assert!(found("gpl").is_empty());
    }
}
