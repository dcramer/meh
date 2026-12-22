use crate::remote::{github_repository, is_plain};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, ops::Range};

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

pub fn full_name(repository: &str, skill: &str) -> String {
    format!("{}:{skill}", pack_name(repository))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_only_here: bool,
}

const SIGNS: [char; 2] = ['/', '$'];

fn is_in_a_name(letter: char) -> bool {
    letter.is_alphanumeric() || "-_.:/".contains(letter)
}

fn may_come_before(letter: char) -> bool {
    letter.is_whitespace() || letter == '('
}

fn is_an_amount(sign: char, name: &str) -> bool {
    sign == '$' && name.starts_with(|first: char| first.is_ascii_digit())
}

pub fn being_named(text: &str, cursor: usize) -> Option<(Range<usize>, &str)> {
    let (before, after) = text.split_at_checked(cursor)?;
    let word = before.rsplit(may_come_before).next()?;
    let at = cursor - word.len();
    let sign = word.chars().next().filter(|sign| SIGNS.contains(sign))?;
    let name = &word[sign.len_utf8()..];
    let is_one = name.chars().all(is_in_a_name)
        && !name.starts_with('/')
        && !is_an_amount(sign, name)
        && !after.starts_with(is_in_a_name);
    is_one.then_some((at..cursor, name))
}

pub fn named(text: &str) -> Vec<(Range<usize>, &str)> {
    let signs = text.match_indices(SIGNS);
    let read = signs.filter_map(|(at, sign)| {
        let before = text[..at].chars().next_back();
        let from = at + sign.len();
        let rest = &text[from..];
        let end = rest.find(|letter| !is_in_a_name(letter));
        let name = rest[..end.unwrap_or(rest.len())].trim_end_matches(['.', ':']);
        let is_one = !name.is_empty() && before.is_none_or(may_come_before);
        is_one.then(|| (at..from + name.len(), name))
    });
    read.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sought<'a> {
    pub source: Option<&'a str>,
    pub which: Which<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which<'a> {
    Name(&'a str),
    Address(&'a str),
}

impl<'a> From<&'a str> for Sought<'a> {
    fn from(text: &'a str) -> Self {
        let Some((scheme, _)) = text.split_once("://") else {
            let (source, name) = text
                .rsplit_once(':')
                .map_or((None, text), |(source, name)| (Some(source), name));
            let which = Which::Name(name);
            return Self { source, which };
        };
        let source = scheme.rsplit_once(':').map(|(source, _)| source);
        let from = source.map_or(0, |source| source.len() + 1);
        Self {
            source,
            which: Which::Address(&text[from..]),
        }
    }
}

pub fn short(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

pub fn called<'a>(name: &str, all: &'a [Skill]) -> Option<&'a Skill> {
    let mut its = all.iter().filter(|skill| short(&skill.name) == name);
    let only = its.next().filter(|_| its.next().is_none());
    all.iter().find(|skill| skill.name == name).or(only)
}

pub fn spelled(text: &str, all: &[Skill], spell: impl Fn(&str) -> String) -> String {
    let (mut said, mut upto) = (String::new(), 0);
    for (place, name) in named(text) {
        if let Some(skill) = called(name, all) {
            said.push_str(&text[upto..place.start]);
            said.push_str(&spell(&skill.name));
            upto = place.end;
        }
    }
    said + &text[upto..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(names: &[&str]) -> Vec<Skill> {
        let skill = |name: &&str| Skill {
            name: (*name).to_owned(),
            ..Skill::default()
        };
        names.iter().map(skill).collect()
    }

    #[test]
    fn a_skill_is_sought_by_where_its_from_and_its_name_or_address() {
        let at = "skill://acme/billing/refunds/SKILL.md";
        for (text, source, which) in [
            ("changelog", None, Which::Name("changelog")),
            (
                "dana-skills:changelog",
                Some("dana-skills"),
                Which::Name("changelog"),
            ),
            (
                "dana/skills:changelog",
                Some("dana/skills"),
                Which::Name("changelog"),
            ),
            (at, None, Which::Address(at)),
            (&format!("acme:{at}"), Some("acme"), Which::Address(at)),
        ] {
            assert_eq!(Sought::from(text), Sought { source, which }, "{text}");
        }
    }

    #[test]
    fn a_name_is_being_typed_after_its_sign() {
        let typing = |text: &str| {
            being_named(text, text.len()).map(|(at, name)| (at.start, name.to_owned()))
        };
        for (text, expected) in [
            ("/", Some((0, ""))),
            ("$sh", Some((0, "sh"))),
            ("use /acme-skills:sh", Some((4, "acme-skills:sh"))),
            ("one\n$ship", Some((4, "ship"))),
            ("é (/ship", Some((4, "ship"))),
            ("and/or", None),
            ("/ship it", None),
            ("$apps/web:de", Some((0, "apps/web:de"))),
            ("//", None),
            ("it cost $5", None),
            ("", None),
            ("ship", None),
        ] {
            let expected = expected.map(|(at, name)| (at, name.to_owned()));
            assert_eq!(typing(text), expected, "{text}");
        }
        assert_eq!(being_named("/ship", 3), None, "in the middle of one");
        assert_eq!(being_named("/sh it", 3), Some((0..3, "sh")));
        assert_eq!(being_named("é", 1), None);
    }

    #[test]
    fn a_name_is_read_whole_with_the_folders_before_it() {
        let names = |text: &str| -> Vec<_> {
            named(text)
                .into_iter()
                .map(|(_, name)| name.to_owned())
                .collect()
        };
        let text = "/ship, then $look (/fix-it). See /etc/hosts, a/b and `$look`: $apps/web:end.";
        assert_eq!(
            names(text),
            ["ship", "look", "fix-it", "etc/hosts", "apps/web:end"]
        );
        assert_eq!(names("$5 / 2"), ["5"]);
    }

    #[test]
    fn a_short_name_works_when_only_one_has_it() {
        let all = all(&[
            "acme-skills:ship",
            "dana:fix",
            "acme-skills:fix",
            "look",
            "other:look",
        ]);
        let full = |name: &str| called(name, &all).map(|skill| skill.name.as_str());
        assert_eq!(full("ship"), Some("acme-skills:ship"));
        assert_eq!(full("dana:fix"), Some("dana:fix"));
        assert_eq!(full("fix"), None);
        assert_eq!(full("look"), Some("look"));
    }

    #[test]
    fn only_known_names_are_spelled_as_an_agent_reads_them() {
        let all = all(&[
            "acme-skills:ship",
            "look",
            "apps/web:deploy",
            "apps/api:deploy",
        ]);
        let for_codex = |text: &str| spelled(text, &all, |name| format!("${name}"));
        assert_eq!(
            for_codex("/ship é $look. Not /nothing, /ship/it, `/ship` or $HOME"),
            "$acme-skills:ship é $look. Not /nothing, /ship/it, `/ship` or $HOME"
        );
        assert_eq!(for_codex("/apps/web:deploy"), "$apps/web:deploy");
        assert_eq!(for_codex("nothing"), "nothing");
    }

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
    fn a_pack_is_named_after_its_repository() {
        assert_eq!(pack_name("acme/agent.skills"), "acme-agent-skills");
        assert_eq!(full_name("acme/skills", "ship"), "acme-skills:ship");
    }
}
