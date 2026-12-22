use super::row_of;
use crate::words::{all, count};
use meh_link::{
    api::{
        Index, OffSkill,
        connector_skills::{
            ConnectorSkill, Difference, FileToReview, GetConnectorSkill, Standing,
            TurnConnectorSkill,
        },
    },
    shared::Whose,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub is: ToReview,
    pub about: String,
    pub is_on: bool,
    pub can_be_used: bool,
    sum: Option<String>,
}

impl Skill {
    pub fn switched(&self) -> Option<TurnConnectorSkill> {
        match self.is_on {
            true => Some(self.is.turns_off()),
            false => Some(self.is.turns_on(self.sum.clone()?)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToReview {
    pub connector: Whose,
    pub uri: String,
    pub name: String,
    pub from: String,
    pub has_changed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skills {
    pub all: Vec<Skill>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub words: String,
    pub about: String,
    pub first: ToReview,
}

pub type Files = Vec<(String, Option<&'static str>)>;

impl ToReview {
    pub fn title(&self) -> String {
        match self.has_changed {
            true => format!("Turn on {} again?", self.name),
            false => format!("Turn on {}?", self.name),
        }
    }

    pub fn about(&self) -> String {
        format!(
            "It's from {}. Agents do what it says, and run what's in it, without asking.",
            self.from
        )
    }

    pub fn reads(&self) -> GetConnectorSkill {
        GetConnectorSkill {
            connector: self.connector,
            uri: self.uri.clone(),
        }
    }

    pub fn turns_on(&self, sum: String) -> TurnConnectorSkill {
        self.turns(Some(sum))
    }

    pub fn turns_off(&self) -> TurnConnectorSkill {
        self.turns(None)
    }

    fn turns(&self, agreed_to: Option<String>) -> TurnConnectorSkill {
        TurnConnectorSkill {
            connector: self.connector,
            uri: self.uri.clone(),
            agreed_to,
        }
    }

    pub fn of(index: &Index, off: &OffSkill) -> Self {
        let from = row_of(index, off.connector).map(|row| row.name);
        let (before, name) = off.name.rsplit_once(':').unwrap_or(("", &off.name));
        Self {
            connector: off.connector,
            uri: off.uri.clone(),
            name: name.to_owned(),
            from: from.unwrap_or_else(|| before.to_owned()),
            has_changed: off.has_changed,
        }
    }

    pub fn files(files: &[FileToReview]) -> Files {
        let words = |since: Difference| match since {
            Difference::Changed => Some("Changed"),
            Difference::New => Some("New"),
            Difference::Gone => Some("Gone"),
            Difference::Nothing => None,
        };
        let files = files.iter();
        let files: Files = files
            .map(|file| (file.path.clone(), words(file.since_last_time)))
            .collect();
        match &files[..] {
            [(_, None)] => vec![],
            _ => files,
        }
    }
}

impl Skills {
    pub(super) fn of(connector: Whose, from: &str, all: Vec<ConnectorSkill>) -> Self {
        let read = |its: ConnectorSkill| Skill {
            is: ToReview {
                connector,
                uri: its.uri,
                name: its.name,
                from: from.to_owned(),
                has_changed: matches!(its.standing, Standing::Changed { .. }),
            },
            about: its.about,
            is_on: its.standing == Standing::On,
            can_be_used: its.standing != Standing::CantBeUsed,
            sum: its.sum,
        };
        Self {
            all: all.into_iter().map(read).collect(),
            has_more: false,
        }
    }

    pub fn how_many(&self) -> String {
        let on = self.all.iter().filter(|skill| skill.is_on).count();
        let there = count(self.all.len() as u64, "skill");
        match on {
            0 => format!("None of {there} on"),
            on => format!("{on} of {there} on"),
        }
    }

    pub fn changed(&self) -> Option<Changed> {
        let changed = self.all.iter().map(|skill| &skill.is);
        let changed: Vec<_> = changed.filter(|skill| skill.has_changed).collect();
        let first = (*changed.first()?).clone();
        let names: Vec<_> = changed.iter().map(|skill| skill.name.clone()).collect();
        let about = match names.len() {
            1 => format!("{} is off until you turn it on again", first.name),
            _ => format!("{} are off until you turn them on again", all(&names)),
        };
        Some(Changed {
            words: format!("{} changed", count(names.len() as u64, "skill")),
            about,
            first,
        })
    }
}

pub fn a_skill_changed(index: &Index) -> bool {
    let services = index.services.keys();
    let on = services.filter(|id| index.state.has_on(id));
    let mut rows = on.filter_map(|id| row_of(index, Whose::Extension(id.parse().ok()?)));
    rows.any(|row| row.skills.changed().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ConnectorId;

    #[test]
    fn a_skill_of_one_file_has_no_list_of_them() {
        let file = |path: &str, since_last_time| FileToReview {
            path: path.to_owned(),
            since_last_time,
        };
        let sheet = |since| file("SKILL.md", since);
        assert!(ToReview::files(&[sheet(Difference::Nothing)]).is_empty());
        let changed = ToReview::files(&[sheet(Difference::Changed)]);
        assert_eq!(changed, [("SKILL.md".to_owned(), Some("Changed"))]);
        let two = [sheet(Difference::Nothing), file("a.sh", Difference::New)];
        assert_eq!(ToReview::files(&two).len(), 2);
    }

    fn skills(all: &[(&str, Standing)]) -> Skills {
        let skill = |(name, standing): &(&str, Standing)| ConnectorSkill {
            uri: format!("skill://{name}/SKILL.md"),
            name: (*name).to_owned(),
            about: String::new(),
            standing: *standing,
            sum: Some(format!("what's in {name}")),
        };
        let connector = ConnectorId::made_at(1).into();
        Skills::of(connector, "Sentry", all.iter().map(skill).collect())
    }

    #[test]
    fn a_connector_says_which_skills_wait_for_you() {
        let changed = Standing::Changed { since_ms: 1 };
        let one = skills(&[("a", Standing::On), ("b", changed), ("c", Standing::Off)]);
        assert_eq!(one.how_many(), "1 of 3 skills on");
        let its = one.changed().unwrap();
        assert_eq!(its.words, "1 skill changed");
        assert_eq!(its.about, "b is off until you turn it on again");
        assert_eq!(its.first.title(), "Turn on b again?");
        let two = skills(&[("a", changed), ("b", changed)]).changed().unwrap();
        assert_eq!(two.words, "2 skills changed");
        assert_eq!(two.about, "a and b are off until you turn them on again");
        let none = skills(&[("a", Standing::Off), ("b", Standing::CantBeUsed)]);
        assert_eq!(
            (none.how_many(), none.changed()),
            ("None of 2 skills on".into(), None)
        );
        assert_eq!(none.all[0].is.title(), "Turn on a?");
        assert!(!none.all[1].can_be_used);
    }

    #[test]
    fn a_switch_says_yes_to_exactly_whats_listed() {
        let changed = Standing::Changed { since_ms: 1 };
        let all = skills(&[("a", Standing::On), ("b", changed), ("c", Standing::Off)]).all;
        let agreed = all.iter().map(|skill| skill.switched().unwrap().agreed_to);
        let agreed: Vec<_> = agreed.collect();
        let yes = |name: &str| Some(format!("what's in {name}"));
        assert_eq!(agreed, [None, yes("b"), yes("c")]);
    }
}
