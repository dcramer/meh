use meh_link::api::{OffSkill, SkillsThere};
use meh_link::find::score;
use meh_proto::{
    goal,
    skills::{Skill, being_named, called, short},
};
use std::{cmp::Reverse, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    written: &'static str,
    about: &'static str,
}

impl Command {
    pub const GOAL: Self = Self {
        written: goal::COMMAND,
        about: "Keep going until this is met",
    };

    fn name(&self) -> &'static str {
        self.written.trim_start_matches('/')
    }
}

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
    pub is_typed: bool,
    pub off: Option<OffSkill>,
}

impl Choice {
    fn starts_with(&self, typed: &str) -> bool {
        let typed = typed.to_lowercase();
        let names = [&*self.name, self.short()];
        names
            .iter()
            .any(|name| name.to_lowercase().starts_with(&typed))
    }

    pub fn short(&self) -> &str {
        &self.name[self.from.len()..]
    }
}

impl Menu {
    pub fn read(
        text: &str,
        cursor: usize,
        there: &SkillsThere,
        commands: &[Command],
    ) -> Option<Self> {
        let all = &there.skills;
        let (place, typed) = being_named(text, cursor)?;
        let sign = text[place.start..].chars().next()?;
        let space = if text.len() == cursor { " " } else { "" };
        let read = |skill: &Skill, off: Option<&OffSkill>| {
            let short = short(&skill.name);
            let score = score(typed, short, &skill.name)?;
            let choice = Choice {
                name: skill.name.clone(),
                about: skill.about.clone(),
                from: skill.name[..skill.name.len() - short.len()].to_owned(),
                written: format!("{sign}{}{space}", skill.name),
                is_typed: off.is_none() && called(typed, all) == Some(skill),
                off: off.cloned(),
            };
            Some((score, choice))
        };
        let on = all.iter().filter_map(|skill| read(skill, None));
        let off = there.off.iter().filter_map(|off| {
            let skill = Skill {
                name: off.name.clone(),
                about: off.about.clone(),
                ..Skill::default()
            };
            read(&skill, Some(off))
        });
        let may_command = sign == '/' && text[..place.start].trim().is_empty();
        let commands = commands.iter().filter(|_| may_command);
        let commands = commands.filter_map(|command| {
            let name = command.name();
            let choice = Choice {
                name: name.to_owned(),
                about: command.about.to_owned(),
                from: String::new(),
                written: format!("{}{space}", command.written),
                is_typed: false,
                off: None,
            };
            Some((true, score(typed, name, name)?, choice))
        });
        let skills = on.chain(off).map(|(score, choice)| (false, score, choice));
        let mut found: Vec<_> = commands.chain(skills).collect();
        found.sort_by_cached_key(|(is_command, score, choice)| {
            let is_it = choice.short() == typed || choice.name == typed;
            let name = choice.short().to_lowercase();
            let starts = choice.starts_with(typed);
            let is_off = choice.off.is_some();
            (
                !is_it,
                !starts,
                !is_command,
                is_off,
                Reverse(*score),
                name,
                choice.from.clone(),
            )
        });
        (!found.is_empty()).then(|| Self {
            place,
            typed: typed.to_owned(),
            choices: found.into_iter().map(|(_, _, choice)| choice).collect(),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::SkillsFrom;
    use meh_proto::id::ConnectorId;

    fn there(skills: impl Into<Vec<Skill>>) -> SkillsThere {
        SkillsThere {
            off: vec![],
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
        let menu = Menu::read(text, text.len(), &all(), &[]);
        let choices = menu.into_iter().flat_map(|menu| menu.choices);
        choices.map(|choice| choice.written).collect()
    }

    #[test]
    fn what_you_type_after_a_sign_finds_skills_by_name_and_by_where_theyre_from() {
        const SHIP: &str = "/acme-skills:ship ";
        const SHIP_IT: &str = "/acme-skills:ship-it ";
        let everything = ["/look ", "/dana:look ", SHIP, SHIP_IT];
        assert_eq!(written("/"), everything);
        assert_eq!(written("use /sh"), [SHIP, SHIP_IT]);
        assert_eq!(written("/it"), [SHIP_IT]);
        assert_eq!(written("$dana"), ["$dana:look "]);
        assert_eq!(written("/acme-skills:ship"), [SHIP, SHIP_IT]);
        for text in ["", "ship", "it cost $5", "/etc/hosts", "/ship it"] {
            assert_eq!(written(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn a_skill_thats_off_comes_after_the_others_and_is_never_just_sent() {
        let off = |name: &str| OffSkill {
            from: SkillsFrom::Connector(ConnectorId::made_at(1).into()),
            id: format!("skill://{name}"),
            name: name.to_owned(),
            about: String::new(),
            was_on: false,
        };
        let there = SkillsThere {
            off: vec![off("sentry:debug"), off("sentry:look")],
            ..all()
        };
        let menu = |text: &str| Menu::read(text, text.len(), &there, &[]).unwrap();
        let choices = menu("/").choices;
        let written: Vec<_> = choices.iter().map(|its| &*its.written).collect();
        let on = [
            "/look ",
            "/dana:look ",
            "/acme-skills:ship ",
            "/acme-skills:ship-it ",
        ];
        assert_eq!(written[..4], on);
        assert_eq!(written[4..], ["/sentry:debug ", "/sentry:look "]);
        assert!(choices[3].off.is_none() && choices[4].off.is_some());
        let named = menu("/debug");
        assert_eq!(named.likely(), Some(0));
        assert!(!named.choices[0].is_typed, "you say yes to it first");
    }

    #[test]
    fn a_command_is_offered_first_and_only_where_a_message_begins() {
        let there = there(["dana:goal", "garden"].map(|name| Skill {
            name: name.to_owned(),
            ..Skill::default()
        }));
        let read = |text: &str| Menu::read(text, text.len(), &there, &[Command::GOAL]);
        let written = |text: &str| -> Vec<_> {
            let choices = read(text).into_iter().flat_map(|menu| menu.choices);
            choices.map(|choice| choice.written).collect()
        };
        assert_eq!(written("/"), ["/goal ", "/garden ", "/dana:goal "]);
        assert_eq!(written("\n /g"), ["/goal ", "/garden ", "/dana:goal "]);
        assert_eq!(written("/goal"), ["/goal ", "/dana:goal "]);
        for text in ["$goal", "use /goal"] {
            assert!(!written(text).contains(&"/goal ".to_owned()), "{text}");
        }
        assert!(
            !read("/goal").unwrap().choices[0].is_typed,
            "it needs words"
        );
        let menu = Menu::read("/go all pass", 3, &there, &[Command::GOAL]).unwrap();
        assert_eq!(menu.choices[0].written, "/goal");
    }

    #[test]
    fn a_name_in_the_middle_gets_no_second_space() {
        let menu = Menu::read("use $sh now", 7, &all(), &[]).unwrap();
        let choice = &menu.choices[0];
        assert_eq!((menu.place, &*choice.written), (4..7, "$acme-skills:ship"));
        assert_eq!((&*choice.from, choice.short()), ("acme-skills:", "ship"));
    }

    #[test]
    fn a_skill_is_typed_once_its_name_is_all_there() {
        let is_typed = |text: &str, at: usize| {
            let menu = Menu::read(text, text.len(), &all(), &[]).unwrap();
            menu.choices[at].is_typed
        };
        assert!(is_typed("/ship", 0));
        assert!(!is_typed("/ship", 1));
        assert!(!is_typed("/shi", 0));
        assert!(is_typed("/acme-skills:ship", 0));
    }

    #[test]
    fn a_skill_is_only_likely_when_its_name_starts_with_what_you_typed() {
        let likely = |text: &str| Menu::read(text, text.len(), &all(), &[]).unwrap().likely();
        for text in ["/", "/SH", "use $lo", "use $acme-skills:s"] {
            assert_eq!(likely(text), Some(0), "{text}");
        }
        for text in ["add a route for /it", "what is it in $"] {
            assert_eq!(likely(text), None, "{text}");
        }
    }

    #[test]
    fn a_short_name_is_enough_before_the_agent_said_which_it_has() {
        let given = [Skill {
            name: "acme-skills:ship".to_owned(),
            about: String::new(),
            ..Skill::default()
        }];
        let given = SkillsThere {
            off: vec![],
            is_all: false,
            ..there(given)
        };
        let menu = Menu::read("/ship", 5, &given, &[]).unwrap();
        assert_eq!(menu.choices[0].written, "/acme-skills:ship ");
        assert!(menu.choices[0].is_typed);
    }

    #[test]
    fn two_folders_may_have_a_skill_of_the_same_name() {
        let skill = |name: &str| Skill {
            name: name.to_owned(),
            about: String::new(),
            ..Skill::default()
        };
        let all = ["apps/web:deploy", "apps/api:deploy"].map(skill);
        let menu = Menu::read("$apps/w", 7, &there(all), &[]).unwrap();
        let written: Vec<_> = menu.choices.iter().map(|its| &*its.written).collect();
        assert_eq!(written, ["$apps/web:deploy "]);
    }
}
