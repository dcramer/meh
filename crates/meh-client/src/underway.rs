use crate::{devices::Shows, limits::capital, sidebar::Page};
use meh_link::api::{
    Index,
    updates::{Of, Stage},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub of: Of,
    pub page: Page,
    pub name: String,
    pub shows: Option<Shows>,
    pub word: String,
    pub why: Option<String>,
}

pub fn has_updated(index: &Index, of: &Of) -> bool {
    let mut rows = index.underway.iter();
    rows.any(|row| row.of == *of && row.is == Stage::Done)
}

pub fn rows(index: &Index, extension: impl Fn(&str) -> String) -> Vec<Row> {
    let rows = index.underway.iter().filter_map(|row| {
        let (page, name) = match &row.of {
            Of::Device { device } => (Page::Devices, index.state.device_name(*device)),
            Of::Agent { agent } => (Page::Profiles, agent.clone()),
            Of::Extension { extension: id } => (Page::Extensions, extension(id)),
            Of::Skills { repository } => {
                let known = index.skills.get(repository).map(|its| its.name.clone());
                let name = known.filter(|name| !name.is_empty());
                (Page::Skills, name.unwrap_or_else(|| repository.clone()))
            }
            Of::Unknown => return None,
        };
        let (shows, word) = match &row.is {
            Stage::Waits => (Some(Shows::Waiting), "Next".to_owned()),
            Stage::Going {
                percent: Some(percent),
            } => (Some(Shows::Sending(*percent)), format!("{percent}%")),
            Stage::Going { percent: None } => (Some(Shows::Restarting), "Updating".to_owned()),
            Stage::Checking => (Some(Shows::Proving), "Updating".to_owned()),
            Stage::Done => (Some(Shows::Updated), "Updated".to_owned()),
            Stage::Failed { .. } => (None, "Failed".to_owned()),
            Stage::Unknown => return None,
        };
        let why = match &row.is {
            Stage::Failed { why } if !why.is_empty() => {
                Some(format!("{}.", capital(why.trim_end_matches('.'))))
            }
            _ => None,
        };
        Some(Row {
            of: row.of.clone(),
            page,
            name,
            shows,
            word,
            why,
        })
    });
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkills, updates::Underway},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::id::DeviceId;

    #[test]
    fn each_row_says_a_name_and_a_word_and_a_newer_gateways_are_left_out() {
        let device = DeviceId::made_at(1);
        let of_skills = Of::Skills {
            repository: "github.com/acme/skills".into(),
        };
        let codex = || Of::Agent {
            agent: "Codex".into(),
        };
        let toy = Of::Extension {
            extension: "own:toy".into(),
        };
        let why = "the disk is full".to_owned();
        let going = |percent| Stage::Going { percent };
        let underway = [
            (Of::Device { device }, going(Some(40))),
            (codex(), going(None)),
            (toy.clone(), Stage::Done),
            (of_skills, Stage::Waits),
            (Of::Device { device }, Stage::Failed { why }),
            (codex(), Stage::Checking),
            (codex(), Stage::Unknown),
            (Of::Unknown, Stage::Done),
        ];
        let mut index = Index {
            underway: underway.map(|(of, is)| Underway { of, is }).into(),
            ..Index::default()
        };
        let key = DeviceKey::generate().public();
        let forge = Device::new("forge".into(), DeviceKind::Computer, key);
        index.state.devices.insert(device, forge);
        let skills = KnownSkills {
            name: "acme/skills".into(),
            ..KnownSkills::default()
        };
        index.skills.insert("github.com/acme/skills".into(), skills);
        let rows = rows(&index, |id| format!("The {id}"));
        let said: Vec<_> = rows
            .iter()
            .map(|row| (row.page, &*row.name, row.shows, &*row.word))
            .collect();
        assert_eq!(
            said,
            [
                (Page::Devices, "forge", Some(Shows::Sending(40)), "40%"),
                (Page::Profiles, "Codex", Some(Shows::Restarting), "Updating"),
                (
                    Page::Extensions,
                    "The own:toy",
                    Some(Shows::Updated),
                    "Updated"
                ),
                (Page::Skills, "acme/skills", Some(Shows::Waiting), "Next"),
                (Page::Devices, "forge", None, "Failed"),
                (Page::Profiles, "Codex", Some(Shows::Proving), "Updating"),
            ]
        );
        assert_eq!(rows[4].why.as_deref(), Some("The disk is full."));
        assert!(has_updated(&index, &toy) && !has_updated(&index, &codex()));
    }
}
