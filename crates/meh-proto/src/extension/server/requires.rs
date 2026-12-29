use super::super::check::{Fix, LONGEST_LACK, Works, short};
use crate::formatting::all;
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

pub const PROGRAMS: &str = "MEH_PROGRAMS";
const MOST: usize = 8;
const MOST_NAMES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
enum Names {
    One(String),
    AnyOf(Vec<String>),
}

impl Names {
    fn all(&self) -> &[String] {
        match self {
            Self::One(name) => std::slice::from_ref(name),
            Self::AnyOf(names) => names,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "Needed")
)]
pub struct RequiredProgram {
    program: Names,
    #[serde(default)]
    app: Option<Names>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
    from: String,
}

pub type FoundPrograms = BTreeMap<String, PathBuf>;

fn numbers(version: &str) -> Vec<u64> {
    let parts = version.split('.').map_while(|part| part.parse().ok());
    parts.collect()
}

fn version_in(said: &str) -> Vec<u64> {
    let words = said.split_whitespace();
    let mut versions = words.filter_map(|word| {
        let word = word.trim_start_matches(|it: char| !it.is_ascii_digit());
        let end = word.find(|it: char| !it.is_ascii_digit() && it != '.');
        let version = numbers(&word[..end.unwrap_or(word.len())]);
        (version.len() > 1).then_some(version)
    });
    versions.next().unwrap_or_default()
}

fn any(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} or {last}", first.join(", ")),
    }
}

impl RequiredProgram {
    pub fn key(&self) -> &str {
        self.program.all().first().map_or("", String::as_str)
    }

    pub fn programs(&self) -> &[String] {
        self.program.all()
    }

    pub fn apps(&self) -> &[String] {
        self.app.as_ref().map_or(&[], Names::all)
    }

    pub fn has_a_version(&self) -> bool {
        self.version.is_some()
    }

    pub fn is_new_enough(&self, said: &str) -> bool {
        let least = self.version.as_deref().map(numbers);
        least.is_none_or(|least| version_in(said) >= least)
    }

    fn words(&self) -> String {
        let name = self.name.as_deref().unwrap_or(self.key());
        match &self.version {
            Some(version) => format!("{name} {version}"),
            None => name.to_owned(),
        }
    }

    fn how(&self) -> String {
        let or_newer = if self.has_a_version() {
            " or newer"
        } else {
            ""
        };
        let programs: Vec<_> = self.programs().iter().map(|it| format!("`{it}`")).collect();
        let apps = match self.apps() {
            [] => String::new(),
            apps => format!(". On a Mac, {} in Applications does too", any(apps)),
        };
        format!(
            "{}{or_newer}, from {}, so that {} is in the PATH{apps}.",
            self.words(),
            self.from,
            any(&programs),
        )
    }

    fn is_fine(&self) -> Result<(), String> {
        let names = [self.programs(), self.apps()].concat();
        let is_plain = |name: &String| {
            let is_fine = |it: char| it.is_ascii_alphanumeric() || " ._+-".contains(it);
            !name.trim().is_empty() && !name.starts_with(['.', '-']) && name.chars().all(is_fine)
        };
        if self.programs().is_empty() || names.len() > MOST_NAMES || !names.iter().all(is_plain) {
            return Err("program and app are names, not paths".to_owned());
        }
        let is_a_number = |version: &String| {
            let parts: Vec<_> = version.split('.').collect();
            parts.iter().all(|part| part.parse::<u64>().is_ok())
        };
        if !self.version.as_ref().is_none_or(is_a_number) {
            return Err("version is a number such as 5.2".to_owned());
        }
        if !self.name.as_ref().is_none_or(is_plain) {
            return Err("name is one a person reads, such as Blender".to_owned());
        }
        let is_an_address = self.from.starts_with("https://");
        match is_an_address
            && !self
                .from
                .contains(|it: char| it.is_whitespace() || it.is_control())
        {
            true => Ok(()),
            false => Err("from is an https address".to_owned()),
        }
    }
}

pub fn are_fine(needed: &[RequiredProgram]) -> Result<(), String> {
    if needed.len() > MOST {
        return Err(format!("at most {MOST}"));
    }
    needed.iter().try_for_each(RequiredProgram::is_fine)
}

pub fn lacking(needed: &[&RequiredProgram]) -> Works {
    let words: Vec<_> = needed.iter().map(|it| it.words()).collect();
    let how: Vec<_> = needed.iter().map(|it| it.how()).collect();
    Works::Missing {
        what: short(&all(&words), LONGEST_LACK),
        fix: Fix {
            setup: Some(how.join("\n")),
            ..Fix::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn needed(it: Value) -> RequiredProgram {
        serde_json::from_value(it).unwrap()
    }

    fn blender() -> RequiredProgram {
        needed(json!({
            "program": "blender", "app": "Blender", "name": "Blender", "version": "5.2",
            "from": "https://www.blender.org/download/",
        }))
    }

    #[test]
    fn a_version_is_the_first_that_it_says() {
        let is = |said: &str| blender().is_new_enough(said);
        assert!(is("Blender 5.2.6 LTS\n\tbuild date: 2026-12-15"));
        assert!(is("Blender 5.2") && is("blender v5.10.1") && is("Blender 6.0-beta"));
        assert!(!is("Blender 5.1.9") && !is("Blender 4.5.2 LTS") && !is("oops") && !is(""));
        let uv = needed(json!({"program": "uv", "from": "https://docs.astral.sh/uv/"}));
        assert!(uv.is_new_enough("oops"));
    }

    #[test]
    fn all_that_lacks_is_said_in_one_line_and_an_agent_hears_how() {
        let uv = needed(json!({"program": "uv", "from": "https://docs.astral.sh/uv/"}));
        let Works::Missing { what, fix } = lacking(&[&blender(), &uv]) else {
            panic!("something lacks");
        };
        assert_eq!(what, "Blender 5.2 and uv");
        let how = "Blender 5.2 or newer, from https://www.blender.org/download/, so that `blender` \
                   is in the PATH. On a Mac, Blender in Applications does too.\n\
                   uv, from https://docs.astral.sh/uv/, so that `uv` is in the PATH.";
        assert_eq!(fix.setup.as_deref(), Some(how));
    }

    #[test]
    fn only_names_and_addresses_are_taken() {
        let with = |more: Value| {
            let mut it = json!({"program": "blender", "from": "https://blender.org"});
            it.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            are_fine(&[needed(it)])
        };
        assert_eq!(with(json!({})), Ok(()));
        assert_eq!(
            with(json!({"program": ["google-chrome", "chromium"]})),
            Ok(())
        );
        for odd in [
            json!({"program": "../blender"}),
            json!({"program": []}),
            json!({"program": "-x"}),
            json!({"app": "a/b"}),
            json!({"version": "new"}),
            json!({"name": " "}),
            json!({"name": "Blender\nand more"}),
            json!({"from": "http://blender.org"}),
            json!({"from": "https://blender.org and more"}),
        ] {
            assert!(with(odd.clone()).is_err(), "{odd}");
        }
    }
}
