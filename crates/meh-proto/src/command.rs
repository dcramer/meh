use serde::{Deserialize, Serialize};

pub const SIGN: char = '/';

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<Suggestion>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub text: String,
    #[serde(default)]
    pub about: String,
}

fn fits(text: &str, longest: usize) -> bool {
    text.chars().count() <= longest && !text.contains(char::is_control)
}

impl Command {
    pub const LONGEST_NAME: usize = 24;
    pub const LONGEST_HINT: usize = 24;
    pub const LONGEST_ABOUT: usize = 60;
    pub const MOST_SUGGESTIONS: usize = 8;

    pub fn is_valid(&self) -> bool {
        let is_a_name = |name: &str| {
            !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c == SIGN)
        };
        let suggestion = |its: &Suggestion| {
            !its.text.trim().is_empty()
                && fits(&its.text, Self::LONGEST_NAME)
                && fits(&its.about, Self::LONGEST_ABOUT)
        };
        is_a_name(&self.name)
            && fits(&self.name, Self::LONGEST_NAME)
            && fits(&self.hint, Self::LONGEST_HINT)
            && fits(&self.about, Self::LONGEST_ABOUT)
            && self.suggestions.len() <= Self::MOST_SUGGESTIONS
            && self.suggestions.iter().all(suggestion)
    }

    pub fn takes_an_argument(&self) -> bool {
        !self.hint.is_empty() || !self.suggestions.is_empty()
    }
}

pub fn split(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix(SIGN)?;
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (name, argument) = rest.split_at(end);
    (!name.is_empty()).then(|| (name, argument.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_the_first_word_after_its_sign() {
        for (text, expected) in [
            ("/goal", Some(("goal", ""))),
            (" \n/goal  all pass ", Some(("goal", "all pass "))),
            ("/goal\nall", Some(("goal", "all"))),
            ("/etc/hosts", Some(("etc/hosts", ""))),
            ("/", None),
            ("/ goal", None),
            ("a /goal", None),
            ("$goal", None),
        ] {
            assert_eq!(split(text), expected, "{text}");
        }
    }

    #[test]
    fn what_wouldnt_fit_in_a_row_isnt_valid() {
        let long = |longest: usize| "a".repeat(longest + 1);
        let its = Command {
            name: "goal".into(),
            about: "a".repeat(Command::LONGEST_ABOUT),
            hint: "é".repeat(Command::LONGEST_HINT),
            suggestions: vec![Suggestion {
                text: "clear".into(),
                about: String::new(),
            }],
        };
        assert!(its.is_valid());
        let changed = |change: fn(&mut Command, &str), longest: usize| {
            let mut its = its.clone();
            change(&mut its, &long(longest));
            its.is_valid()
        };
        assert!(!changed(|its, long| its.hint = long.into(), 24));
        assert!(!changed(|its, long| its.name = long.into(), 24));
        assert!(!changed(|its, long| its.about = long.into(), 60));
        assert!(!changed(
            |its, long| its.suggestions[0].text = long.into(),
            24
        ));
        assert!(!changed(|its, _| its.hint = "a\nb".into(), 24));
        assert!(!changed(|its, _| its.name = "a b".into(), 24));
        let many =
            |its: &mut Command, _: &str| its.suggestions = vec![its.suggestions[0].clone(); 9];
        assert!(!changed(many, 0));
    }
}
