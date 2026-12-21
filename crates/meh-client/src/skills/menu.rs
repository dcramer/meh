use meh_link::api::SkillsThere;
use meh_link::find::score;
use meh_proto::skills::{Skill, being_named, short, shortest};
use std::{cmp::Reverse, ops::Range};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub place: Range<usize>,
    pub typed: String,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub about: String,
    pub from: String,
    pub written: String,
    full: String,
    shortest: String,
}

impl Choice {
    fn starts_with(&self, typed: &str) -> bool {
        let typed = typed.to_lowercase();
        let names = [&self.name, &self.full];
        names
            .iter()
            .any(|name| name.to_lowercase().starts_with(&typed))
    }

    fn is(&self, typed: &str) -> bool {
        self.full == typed || self.shortest == typed
    }
}

impl Menu {
    pub fn read(text: &str, cursor: usize, there: &SkillsThere) -> Option<Self> {
        let all = &there.skills;
        let (place, typed) = being_named(text, cursor)?;
        let sign = text[place.start..].chars().next()?;
        let space = if text.len() == cursor { " " } else { "" };
        let read = |skill: &Skill| {
            let short = short(&skill.name);
            let score = score(typed, short, &skill.name)?;
            let mut choice = Choice {
                name: short.to_owned(),
                about: skill.about.clone(),
                from: from(&skill.name).to_owned(),
                written: String::new(),
                full: skill.name.clone(),
                shortest: shortest(skill, all).to_owned(),
            };
            let name = match there.is_all {
                true => &choice.shortest,
                false => &choice.full,
            };
            choice.written = format!("{sign}{name}{space}");
            Some((score, choice))
        };
        let mut found: Vec<_> = all.iter().filter_map(read).collect();
        found.sort_by_cached_key(|(score, choice)| {
            let is_it = choice.name == typed || choice.full == typed;
            let name = choice.name.to_lowercase();
            let starts = choice.starts_with(typed);
            (!is_it, !starts, Reverse(*score), name, choice.from.clone())
        });
        (!found.is_empty()).then(|| Self {
            place,
            typed: typed.to_owned(),
            choices: found.into_iter().map(|(_, choice)| choice).collect(),
        })
    }

    pub fn likely(&self) -> Option<usize> {
        let first = self.choices.first()?;
        let is_likely = match self.typed.is_empty() {
            true => self.place.start == 0,
            false => first.starts_with(&self.typed),
        };
        is_likely.then_some(0)
    }

    pub fn is_typed(&self, choice: &Choice) -> bool {
        choice.is(&self.typed)
    }
}

fn from(name: &str) -> &str {
    name.rsplit_once(':').map_or("", |(from, _)| from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(skills: impl Into<Vec<Skill>>) -> SkillsThere {
        SkillsThere {
            skills: skills.into(),
            is_all: true,
            is_looking: false,
        }
    }

    fn all() -> SkillsThere {
        let names = [
            "look",
            "acme-skills:ship-it",
            "acme-skills:ship",
            "dana:look",
        ];
        let skill = |name: &str| Skill {
            name: name.to_owned(),
            about: String::new(),
            ..Skill::default()
        };
        there(names.map(skill))
    }

    fn written(text: &str) -> Vec<String> {
        let menu = Menu::read(text, text.len(), &all());
        let choices = menu.into_iter().flat_map(|menu| menu.choices);
        choices.map(|choice| choice.written).collect()
    }

    #[test]
    fn what_you_type_after_a_sign_finds_skills_by_name_and_by_where_theyre_from() {
        let everything = ["/look ", "/dana:look ", "/ship ", "/ship-it "];
        assert_eq!(written("/"), everything);
        assert_eq!(written("use $sh"), ["$ship ", "$ship-it "]);
        assert_eq!(written("$it"), ["$ship-it "]);
        assert_eq!(written("$dana"), ["$dana:look "]);
        assert_eq!(written("$acme-skills:ship"), ["$ship ", "$ship-it "]);
        for text in ["", "ship", "it cost $5", "/etc/hosts", "/ship it"] {
            assert_eq!(written(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn a_name_in_the_middle_gets_no_second_space() {
        let menu = Menu::read("use $sh now", 7, &all()).unwrap();
        assert_eq!((menu.place, &*menu.choices[0].written), (4..7, "$ship"));
    }

    #[test]
    fn a_skill_is_typed_once_its_name_is_all_there() {
        let is_typed = |text: &str, at: usize| {
            let menu = Menu::read(text, text.len(), &all()).unwrap();
            menu.is_typed(&menu.choices[at])
        };
        assert!(is_typed("/ship", 0));
        assert!(!is_typed("/ship", 1));
        assert!(!is_typed("/shi", 0));
        assert!(is_typed("/acme-skills:ship", 0));
    }

    #[test]
    fn a_skill_is_only_likely_when_its_name_starts_with_what_you_typed() {
        let likely = |text: &str| Menu::read(text, text.len(), &all()).unwrap().likely();
        for text in ["/", "/SH", "use $lo", "use $acme-skills:s"] {
            assert_eq!(likely(text), Some(0), "{text}");
        }
        for text in ["add a route for /it", "what is it in $"] {
            assert_eq!(likely(text), None, "{text}");
        }
    }

    #[test]
    fn what_meh_gives_is_written_in_full_since_the_agent_may_have_another_of_that_name() {
        let given = [Skill {
            name: "acme-skills:ship".to_owned(),
            about: String::new(),
            ..Skill::default()
        }];
        let given = SkillsThere {
            is_all: false,
            ..there(given)
        };
        let menu = Menu::read("/ship", 5, &given).unwrap();
        assert_eq!(menu.choices[0].written, "/acme-skills:ship ");
        assert!(menu.is_typed(&menu.choices[0]), "the agent knows which");
    }

    #[test]
    fn two_folders_may_have_a_skill_of_the_same_name() {
        let skill = |name: &str| Skill {
            name: name.to_owned(),
            about: String::new(),
            ..Skill::default()
        };
        let all = ["apps/web:deploy", "apps/api:deploy"].map(skill);
        let menu = Menu::read("$apps/w", 7, &there(all)).unwrap();
        let written: Vec<_> = menu.choices.iter().map(|its| &*its.written).collect();
        assert_eq!(written, ["$apps/web:deploy "]);
    }
}
