use crate::pr::{github_repository, is_plain};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Picked {
    All,
    Only(BTreeSet<String>),
}

impl Default for Picked {
    fn default() -> Self {
        Self::Only(BTreeSet::new())
    }
}

impl Picked {
    pub fn has(&self, skill: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(some) => some.contains(skill),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Only(some) if some.is_empty())
    }

    #[must_use]
    pub fn with<'a>(&self, all: impl Iterator<Item = &'a str>, skill: &str, on: bool) -> Self {
        let mut some = match self {
            Self::All => all.map(str::to_owned).collect(),
            Self::Only(some) => some.clone(),
        };
        if on {
            some.insert(skill.to_owned());
        } else {
            some.remove(skill);
        }
        Self::Only(some)
    }
}

pub fn repository_of(typed: &str) -> Option<String> {
    let typed = typed.trim().trim_end_matches('/');
    let without_page = typed.split_once("/tree/").or(typed.split_once("/blob/"));
    let typed = without_page.map_or(typed, |(before, _)| before);
    let named = || {
        let (owner, name) = typed.trim_end_matches(".git").split_once('/')?;
        let is_a_name = is_plain(owner) && is_plain(name);
        is_a_name.then(|| format!("{owner}/{name}"))
    };
    let found = github_repository(typed).or_else(named)?;
    Some(found.to_ascii_lowercase())
}

pub fn pack_name(repository: &str) -> String {
    let plain = |letter: char| match letter {
        letter if letter.is_ascii_alphanumeric() => letter.to_ascii_lowercase(),
        _ => '-',
    };
    repository.chars().map(plain).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_is_read_from_its_name_or_any_of_its_addresses() {
        for typed in [
            "acme/skills",
            " Acme/Skills ",
            "https://github.com/acme/skills",
            "https://github.com/acme/skills.git",
            "https://github.com/acme/skills/",
            "git@github.com:acme/skills.git",
            "https://github.com/acme/skills/tree/main/skills/ship",
            "https://github.com/acme/skills/blob/main/skills/ship/SKILL.md",
        ] {
            assert_eq!(
                repository_of(typed).as_deref(),
                Some("acme/skills"),
                "{typed}"
            );
        }
        for typed in [
            "",
            "acme",
            "acme/",
            "/skills",
            "../..",
            "acme/skills/more",
            "https://gitlab.com/acme/skills",
        ] {
            assert_eq!(repository_of(typed), None, "{typed}");
        }
    }

    #[test]
    fn turning_one_off_keeps_the_others_and_no_new_ones() {
        let all = ["fix", "ship"];
        let without = Picked::All.with(all.into_iter(), "fix", false);
        assert_eq!(without, Picked::Only(["ship".to_owned()].into()));
        assert!(!without.has("added-later"));
        let with = without.with(all.into_iter(), "fix", true);
        assert!(with.has("fix") && with.has("ship"));
    }

    #[test]
    fn a_pack_is_named_after_its_repository() {
        assert_eq!(pack_name("acme/agent.skills"), "acme-agent-skills");
    }
}
