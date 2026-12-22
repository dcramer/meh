pub mod details;
mod menu;
mod offers;
mod wanted;

pub use menu::{Choice, Menu};
pub use offers::Offers;
pub use wanted::{Wanted, wanted};

use crate::words::{ago, count, sentence};
use meh_link::{
    api::{
        Index,
        settings::{Change, Pick},
    },
    shared,
};
use meh_proto::skills::Picked;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(u64);

impl Id {
    pub fn of(repository: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        repository.hash(&mut hasher);
        Self(hasher.finish())
    }

    pub fn find(self, state: &shared::State) -> Option<&String> {
        state.skills.keys().find(|its| Self::of(its) == self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub id: Id,
    pub repository: String,
    pub name: String,
    pub group: Option<String>,
    pub picked: Picked,
    pub skills: Vec<Skill>,
    pub waits: Option<Waits>,
    pub is_checking: bool,
    pub trouble: Option<String>,
    pub checked_ms: Option<u64>,
    pub updated_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub about: String,
    pub is_on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub title: String,
    pub about: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waits {
    pub changed: Vec<String>,
    pub newest: String,
    pub compared: String,
}

impl Waits {
    pub fn words(&self) -> String {
        format!("{} changed", self.changed.len())
    }
}

impl Repository {
    pub fn is_reading(&self) -> bool {
        self.skills.is_empty() && self.trouble.is_none()
    }

    pub fn is_all(&self) -> bool {
        self.picked == Picked::All
    }

    pub fn how_many(&self) -> String {
        let all = self.skills.len();
        match self.skills.iter().filter(|skill| skill.is_on).count() {
            _ if all == 0 => String::new(),
            _ if self.is_all() => format!("All {}", count(all as u64, "skill")),
            0 => format!("None of {} on", count(all as u64, "skill")),
            on => format!("{on} of {} on", count(all as u64, "skill")),
        }
    }

    pub fn updated(&self, now: u64) -> Option<String> {
        let at = self.updated_ms?;
        Some(format!("Updated {}", ago(at, now)))
    }

    pub fn standing(&self, now: u64) -> Option<Standing> {
        if self.is_reading() {
            return None;
        }
        let checked = self.checked_ms;
        let checked = checked.map(|at| format!("Checked {}", ago(at, now)));
        let title = match (&self.waits, &self.trouble) {
            (_, Some(why)) => sentence(why),
            (Some(waits), None) => waits.words(),
            (None, None) => "Up to date".into(),
        };
        let changed = self.waits.as_ref().map(|waits| waits.changed.join(", "));
        let updated = match (&changed, self.updated_ms) {
            (Some(_), Some(at)) => Some(format!("Last updated {}", ago(at, now))),
            _ => self.updated(now),
        };
        let about = changed.into_iter().chain(updated).chain(checked);
        Some(Standing {
            title,
            about: about.collect::<Vec<_>>().join(". "),
        })
    }

    pub fn turn(&self, skill: &str, on: bool) -> Change {
        let skill = skill.to_owned();
        self.pick(match on {
            true => Pick::Also(skill),
            false => Pick::Without {
                skill,
                all: self.skills.iter().map(|its| its.name.clone()).collect(),
            },
        })
    }

    pub fn turn_all(&self, on: bool) -> Change {
        self.pick(match on {
            true => Pick::All,
            false => Pick::Nothing,
        })
    }

    fn pick(&self, pick: Pick) -> Change {
        Change::Skills {
            repository: self.repository.clone(),
            pick,
        }
    }

    pub fn page(&self) -> String {
        format!("https://github.com/{}", self.name)
    }
}

pub fn repositories(index: &Index) -> Vec<Repository> {
    let mut all: Vec<_> = index
        .state
        .skills
        .iter()
        .map(|(repository, its)| read(index, repository, its))
        .collect();
    all.sort_by_key(|it| it.name.to_lowercase());
    all
}

pub fn repository(index: &Index, id: Id) -> Option<Repository> {
    let repository = id.find(&index.state)?;
    Some(read(index, repository, index.state.skills.get(repository)?))
}

pub fn last_checked(all: &[Repository], now: u64) -> Option<String> {
    let checked = all.iter().filter_map(|it| it.checked_ms).min()?;
    Some(format!("Checked {}", ago(checked, now)))
}

fn read(index: &Index, repository: &str, its: &shared::Skills) -> Repository {
    let known = index.skills.get(repository).cloned().unwrap_or_default();
    let look = index.look_at_skills_of(repository);
    let name = match known.name.is_empty() {
        true => repository.to_owned(),
        false => known.name,
    };
    let compared = format!(
        "https://github.com/{name}/compare/{}..{}",
        known.commit, known.newest
    );
    let waits = (!known.changed.is_empty()).then_some(Waits {
        changed: known.changed,
        newest: known.newest,
        compared,
    });
    let skills = known.skills.into_iter().map(|skill| Skill {
        is_on: its.picked.has(&skill.name),
        name: skill.name,
        about: skill.about,
    });
    Repository {
        id: Id::of(repository),
        repository: repository.to_owned(),
        name,
        group: its.group.clone(),
        picked: its.picked.clone(),
        skills: skills.collect(),
        waits,
        is_checking: look.since_ms.is_some() && look.is_asked,
        trouble: look.trouble,
        checked_ms: look.last_ms,
        updated_ms: Some(known.updated_ms).filter(|at| *at > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{
        KnownSkill, KnownSkills,
        work::{Doing, Key, Kind},
    };
    use meh_link::shared::Skills;

    fn index(picked: Picked, known: Option<KnownSkills>) -> Index {
        let mut index = Index::default();
        let repository = "acme/skills".to_owned();
        let skills = Skills {
            picked,
            ..Skills::default()
        };
        index.state.skills.insert(repository.clone(), skills);
        index.skills.extend(known.map(|known| (repository, known)));
        index
    }

    fn known() -> KnownSkills {
        let skill = |name: &str| KnownSkill {
            name: name.into(),
            ..KnownSkill::default()
        };
        KnownSkills {
            name: "Acme/skills".into(),
            commit: "a".into(),
            newest: "b".into(),
            skills: vec![skill("ship"), skill("test")],
            changed: vec!["ship".into()],
            ..KnownSkills::default()
        }
    }

    fn one(index: &Index) -> Repository {
        let mut all = repositories(index);
        assert_eq!(repository(index, all[0].id).as_ref(), all.first());
        all.remove(0)
    }

    #[test]
    fn a_repository_says_how_many_are_on_and_changes_show_right_away() {
        let mut index = index(Picked::default(), Some(known()));
        assert_eq!(one(&index).how_many(), "None of 2 skills on");
        let change = one(&index).turn("ship", true);
        index.state.show(&change, 1).unwrap();
        assert_eq!(one(&index).how_many(), "1 of 2 skills on");
        let change = one(&index).turn_all(true);
        index.state.show(&change, 1).unwrap();
        assert_eq!(one(&index).how_many(), "All 2 skills");
        let change = one(&index).turn("ship", false);
        index.state.show(&change, 1).unwrap();
        assert_eq!(one(&index).how_many(), "1 of 2 skills on");
        let change = one(&index).turn("test", false);
        index.state.show(&change, 1).unwrap();
        assert_eq!(one(&index).how_many(), "None of 2 skills on");
    }

    #[test]
    fn a_change_waits_with_a_page_that_shows_all_of_it() {
        let index = index(Picked::All, Some(known()));
        let waits = one(&index).waits.unwrap();
        assert_eq!(waits.words(), "1 changed");
        let compared = "https://github.com/Acme/skills/compare/a..b";
        assert_eq!((&*waits.compared, &*waits.newest), (compared, "b"));
    }

    #[test]
    fn a_repository_says_when_it_was_updated_and_checked() {
        const MINUTE: u64 = 60_000;
        let now = 1_000 * MINUTE;
        let known = KnownSkills {
            updated_ms: now - 120 * MINUTE,
            ..known()
        };
        let mut index = index(Picked::All, Some(known));
        let look = |index: &mut Index, trouble: Option<&str>| {
            let doing = Doing {
                last_ms: Some(now - 4 * MINUTE),
                trouble: trouble.map(str::to_owned),
                ..Doing::default()
            };
            index
                .work
                .insert(Key::new(Kind::Skills, "acme/skills"), doing);
        };
        let said = |index: &Index| {
            let its = one(index).standing(now).unwrap();
            (its.title, its.about)
        };
        let is = |title: &str, about: &str| (title.to_owned(), about.to_owned());
        look(&mut index, None);
        let about = "ship. Last updated 2 hours ago. Checked 4 minutes ago";
        assert_eq!(said(&index), is("1 changed", about));
        let its = index.skills.get_mut("acme/skills").unwrap();
        its.changed.clear();
        let about = "Updated 2 hours ago. Checked 4 minutes ago";
        assert_eq!(said(&index), is("Up to date", about));
        look(&mut index, Some("couldn't reach GitHub"));
        assert_eq!(said(&index), is("Couldn't reach GitHub.", about));
        let its = index.skills.get_mut("acme/skills").unwrap();
        *its = KnownSkills::default();
        index.work.clear();
        assert_eq!(one(&index).standing(now), None, "it's still being read");
    }

    #[test]
    fn a_new_repository_is_read_until_its_skills_or_a_reason_is_there() {
        let mut index = index(Picked::default(), None);
        assert!(one(&index).is_reading());
        let doing = Doing {
            trouble: Some("it has no skills".into()),
            ..Doing::default()
        };
        index
            .work
            .insert(Key::new(Kind::Skills, "acme/skills"), doing);
        assert!(!one(&index).is_reading());
        index.work.clear();
        index.skills.insert("acme/skills".into(), known());
        assert!(!one(&index).is_reading());
    }

    #[test]
    fn how_a_check_goes_comes_from_what_the_gateway_works_on() {
        let mut index = index(Picked::All, Some(known()));
        assert!(!one(&index).is_checking);
        let mut doing = Doing {
            since_ms: Some(9),
            is_asked: true,
            last_ms: Some(5),
            trouble: Some("it's too big a repository".into()),
            again_ms: None,
        };
        let key = Key::new(Kind::Skills, "acme/skills");
        index.work.insert(key.clone(), doing.clone());
        let its = one(&index);
        assert!(its.is_checking);
        assert_eq!(its.checked_ms, Some(5));
        assert_eq!(its.trouble.as_deref(), Some("it's too big a repository"));
        doing.is_asked = false;
        index.work.insert(key, doing);
        assert!(!one(&index).is_checking, "by itself it does so unseen");
    }
}
