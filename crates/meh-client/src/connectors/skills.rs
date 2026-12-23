use super::row_of;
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
    pub has_newer: bool,
    pub sum: Option<String>,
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
            has_newer: its.newer_ms.is_some(),
            sum: its.sum,
        };
        Self {
            all: all.into_iter().map(read).collect(),
            has_more: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_says_if_you_had_it_on_before() {
        let mut its = ToReview {
            connector: Whose::Connector(meh_proto::id::ConnectorId::made_at(1)),
            uri: "skill://plan/SKILL.md".into(),
            name: "plan".into(),
            from: "Linear".into(),
            has_changed: false,
        };
        assert_eq!(its.title(), "Turn on plan?");
        its.has_changed = true;
        assert_eq!(its.title(), "Turn on plan again?");
    }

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
}
