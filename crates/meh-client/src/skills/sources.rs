use super::{Id, Repository, Turn, Which, repositories, repository};
use crate::{
    connectors::{self, Row},
    extensions::icon_of,
    project_page::Icon,
    words::count,
};
use meh_link::{
    api::{
        Index,
        settings::{Change, Pick},
    },
    shared::{SkillsFrom, Whose},
};
use std::collections::{BTreeMap, BTreeSet};

const MOST_NAMED: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Repository(Id),
    Connector(Whose),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Changed,
    Wanted { since_ms: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub which: Which,
    pub about: String,
    pub is_on: bool,
    pub can_be_used: bool,
    pub why: Option<Why>,
    pub newer: Option<Newer>,
    sum: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Newer {
    Changed,
    Added,
    Gone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Review {
    pub why: String,
    pub first: Option<Which>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub origin: Origin,
    pub name: String,
    pub icon: Icon,
    pub only_for: Option<String>,
    pub skills: Vec<Skill>,
    pub has_more: bool,
    pub is_reading: bool,
    pub is_checking: bool,
    pub trouble: Option<String>,
    pub review: Option<Review>,
}

type Wanted = BTreeMap<SkillsFrom, BTreeMap<String, u64>>;

impl Why {
    pub fn words(self) -> &'static str {
        match self {
            Self::Changed => "Changed, so it's off until you've looked",
            Self::Wanted { .. } => "An agent wants this",
        }
    }
}

impl Newer {
    pub fn words(self) -> &'static str {
        match self {
            Self::Changed => "There's a new version. The old one is still on",
            Self::Added => "It's new, and not on yet",
            Self::Gone => "The new version doesn't have it. The old one is still on",
        }
    }

    fn about_one(self, name: &str) -> String {
        match self {
            Self::Changed => format!("{name} has a new version. The old one is still on"),
            Self::Added => format!("{name} is new, and not on yet"),
            Self::Gone => format!("{name} isn't in the new version. The old one is still on"),
        }
    }

    fn about_all(all: &[(&String, Self)]) -> Option<String> {
        let many = || count(all.len() as u64, "skill");
        let are_all = |kind| all.iter().all(|(_, its)| *its == kind);
        Some(match all {
            [] => return None,
            [(name, kind)] => kind.about_one(name),
            _ if are_all(Self::Changed) => {
                format!("{} have new versions. The old ones are still on", many())
            }
            _ if are_all(Self::Added) => format!("{} are new, and not on yet", many()),
            _ => format!("{} changed. What was on still is", many()),
        })
    }
}

impl Skill {
    pub fn has_its_own_review(&self) -> bool {
        self.newer.is_some() && matches!(self.which, Which::Connector(_))
    }

    pub fn turned_on(&self) -> Option<Turn> {
        match &self.which {
            Which::Connector(it) => Some(Turn::Connector(it.turns_on(self.sum.clone()?))),
            which => which.also().map(Turn::Repository),
        }
    }

    pub fn turned_off(&self, index: &Index) -> Option<Turn> {
        match &self.which {
            Which::Connector(it) => Some(Turn::Connector(it.turns_off())),
            Which::Repository { id, skill, .. } => {
                let its = repository(index, *id)?;
                Some(Turn::Repository(its.without(skill)))
            }
            Which::Project { .. } => None,
        }
    }

    pub fn switched(&self, index: &Index) -> Option<Turn> {
        match self.is_on {
            true => self.turned_off(index),
            false => self.turned_on(),
        }
    }

    pub fn left_off(&self) -> Option<Turn> {
        match &self.which {
            Which::Connector(it) => Some(Turn::Connector(it.turns_off())),
            Which::Repository {
                repository, skill, ..
            } => Some(Turn::Repository(Change::Skills {
                repository: repository.clone(),
                pick: Pick::LeaveOff(skill.clone()),
            })),
            Which::Project { .. } => None,
        }
    }
}

impl Source {
    pub fn how_many(&self) -> String {
        let on = self.skills.iter().filter(|skill| skill.is_on).count();
        match self.skills.len() {
            0 => String::new(),
            all => format!("{on} of {all}"),
        }
    }

    pub fn is_any_on(&self) -> bool {
        self.skills.iter().any(|skill| skill.is_on)
    }

    pub fn names(&self) -> String {
        let mut skills: Vec<_> = self.skills.iter().collect();
        skills.sort_by_key(|skill| !skill.is_on);
        let names = skills.iter().map(|skill| skill.which.name());
        names.take(MOST_NAMED).collect::<Vec<_>>().join(", ")
    }

    pub fn urgent_first(&self) -> Vec<&Skill> {
        let mut skills: Vec<_> = self.skills.iter().collect();
        skills.sort_by_key(|skill| (skill.why.is_none(), skill.newer.is_none()));
        skills
    }

    pub fn wanted(&self) -> Vec<&Skill> {
        let since_ms = |skill: &&Skill| match skill.why {
            Some(Why::Wanted { since_ms }) => Some(since_ms),
            _ => None,
        };
        let mut all: Vec<_> = self.skills.iter().collect();
        all.retain(|skill| since_ms(skill).is_some());
        all.sort_by_key(since_ms);
        all
    }

    fn to_review(&self, newer: &[(&String, Newer)]) -> Option<Review> {
        let changed = self.skills.iter();
        let changed: Vec<_> = changed
            .filter(|skill| skill.why == Some(Why::Changed))
            .collect();
        let wanted = self.wanted();
        let many = |all: usize| count(all as u64, "skill");
        let why = match (&changed[..], &wanted[..]) {
            ([one], _) => format!("{} changed, so it's off", one.which.name()),
            ([_, ..], _) => format!("{} changed, so they're off", many(changed.len())),
            ([], [one]) => format!("An agent wants {}", one.which.name()),
            ([], [_, ..]) => format!("Agents want {}", many(wanted.len())),
            ([], []) => Newer::about_all(newer)?,
        };
        let mut its_own = self
            .skills
            .iter()
            .filter(|skill| skill.has_its_own_review());
        let first = changed.first().or(wanted.first()).copied();
        let first = first.or_else(|| its_own.next());
        let first = first.map(|skill| skill.which.clone());
        Some(Review { why, first })
    }
}

fn wanted(index: &Index) -> Wanted {
    let mut all = Wanted::new();
    for (from, which, asked) in index.wanted_skills_that_are_off() {
        let its = all.entry(from.clone()).or_default();
        its.insert(which.to_owned(), asked.at_ms);
    }
    all
}

fn why(wanted: &Wanted, from: &SkillsFrom, which: &str) -> Option<Why> {
    let since_ms = *wanted.get(from)?.get(which)?;
    Some(Why::Wanted { since_ms })
}

fn newer<'a>(index: &'a Index, it: &Repository) -> Vec<(&'a String, Newer)> {
    let had: BTreeSet<_> = it.skills.iter().map(|skill| &skill.name).collect();
    let gone = index.skills.get(&it.repository).map(|its| &its.gone);
    let kind = |name: &String| match gone.is_some_and(|gone| gone.contains(name)) {
        true => Newer::Gone,
        false if had.contains(name) => Newer::Changed,
        false => Newer::Added,
    };
    let names = index.skills_to_review(&it.repository);
    names.map(|name| (name, kind(name))).collect()
}

fn from_repository(index: &Index, wanted: &Wanted, it: Repository) -> Source {
    let newer = newer(index, &it);
    let kinds: BTreeMap<_, _> = newer.iter().copied().collect();
    let from = SkillsFrom::Repository(it.repository.clone());
    let skills = it.skills.iter().map(|skill| Skill {
        which: Which::Repository {
            id: it.id,
            repository: it.repository.clone(),
            skill: skill.name.clone(),
        },
        about: skill.about.clone(),
        is_on: skill.is_on,
        can_be_used: true,
        why: why(wanted, &from, &skill.name),
        newer: kinds.get(&skill.name).copied(),
        sum: None,
    });
    let skills: Vec<_> = skills.collect();
    let source = Source {
        origin: Origin::Repository(it.id),
        skills,
        icon: Icon::Of("book-open"),
        has_more: false,
        is_reading: it.is_reading(),
        is_checking: it.is_checking,
        name: it.name,
        only_for: it.group,
        trouble: it.trouble,
        review: None,
    };
    Source {
        review: source.to_review(&newer),
        ..source
    }
}

fn from_connector(index: &Index, wanted: &Wanted, it: Row) -> Option<Source> {
    if it.skills.all.is_empty() && !it.skills.has_more {
        return None;
    }
    let from = SkillsFrom::Connector(it.id);
    let skills = it.skills.all.into_iter().map(|skill| Skill {
        why: match skill.is.has_changed {
            true => Some(Why::Changed),
            false => why(wanted, &from, &skill.is.uri),
        },
        newer: skill.has_newer.then_some(Newer::Changed),
        sum: skill.sum,
        about: skill.about,
        is_on: skill.is_on,
        can_be_used: skill.can_be_used,
        which: Which::Connector(skill.is),
    });
    let source = Source {
        origin: Origin::Connector(it.id),
        skills: skills.collect(),
        icon: match it.id {
            Whose::Connector(_) => Icon::Site(it.site),
            Whose::Extension(id) => Icon::Extension(icon_of(&index.state, id)),
        },
        name: it.name,
        only_for: it.only_for,
        has_more: it.skills.has_more,
        is_reading: false,
        is_checking: it.is_being_tried,
        trouble: None,
        review: None,
    };
    let newer = source.skills.iter();
    let newer: Vec<_> = newer
        .filter_map(|skill| Some((skill.which.name().to_owned(), skill.newer?)))
        .collect();
    let newer: Vec<_> = newer.iter().map(|(name, its)| (name, *its)).collect();
    Some(Source {
        review: source.to_review(&newer),
        ..source
    })
}

fn connector(index: &Index, wanted: &Wanted, whose: Whose) -> Option<Source> {
    let is_on = match whose {
        Whose::Connector(_) => true,
        Whose::Extension(id) => index.state.has_on(id.as_str()),
    };
    let row = connectors::row_of(index, whose).filter(|_| is_on)?;
    from_connector(index, wanted, row)
}

pub fn sources(index: &Index) -> Vec<Source> {
    let wanted = wanted(index);
    let repositories = repositories(index).into_iter();
    let repositories = repositories.map(|it| from_repository(index, &wanted, it));
    let connectors = index.state.connectors.keys().copied().map(Whose::from);
    let extensions = index.services.keys();
    let extensions = extensions.filter_map(|id| Some(Whose::Extension(id.parse().ok()?)));
    let connectors = connectors.chain(extensions);
    let connectors = connectors.filter_map(|whose| connector(index, &wanted, whose));
    let mut all: Vec<_> = repositories.chain(connectors).collect();
    all.sort_by_key(|it| (it.review.is_none(), it.name.to_lowercase()));
    all
}

pub fn source(index: &Index, origin: Origin) -> Option<Source> {
    let wanted = wanted(index);
    match origin {
        Origin::Repository(id) => {
            repository(index, id).map(|it| from_repository(index, &wanted, it))
        }
        Origin::Connector(whose) => connector(index, &wanted, whose),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            KnownSkill, KnownSkills,
            connector_skills::{ConnectorSkill, Standing},
            connectors::ConnectorState,
        },
        shared::{Connector, McpServer, Skills, UsedIn},
    };
    use meh_proto::{id::ConnectorId, skills::Picked};

    const REPOSITORY: &str = "acme/skills";

    fn linear(index: &Index) -> Whose {
        let mut connectors = index.state.connectors.keys();
        (*connectors.next().unwrap()).into()
    }

    fn index(picked: Picked, standings: &[(&str, Standing)]) -> Index {
        let mut index = Index::default();
        let skills = Skills {
            picked,
            ..Skills::default()
        };
        index.state.skills.insert(REPOSITORY.into(), skills);
        let skill = |name: &str| KnownSkill {
            name: name.into(),
            ..KnownSkill::default()
        };
        let known = KnownSkills {
            name: "Acme/skills".into(),
            skills: vec![skill("ship"), skill("test")],
            ..KnownSkills::default()
        };
        index.skills.insert(REPOSITORY.into(), known);
        let linear = Connector {
            name: "Linear".into(),
            server: McpServer::Http {
                url: "https://mcp.linear.app/mcp".into(),
                secrets: [].into(),
                sign_in: false,
            },
            used_in: UsedIn::default(),
        };
        let id = ConnectorId::made_at(1);
        index.state.connectors.insert(id, linear);
        let skill = |(name, standing): &(&str, Standing)| ConnectorSkill {
            uri: format!("skill://{name}/SKILL.md"),
            name: (*name).into(),
            about: String::new(),
            standing: *standing,
            sum: Some(format!("what's in {name}")),
            newer_ms: None,
        };
        let state = ConnectorState {
            skills: standings.iter().map(skill).collect(),
            ..ConnectorState::default()
        };
        index.connectors.insert(id, state);
        index
    }

    fn says(index: &Index) -> Vec<(String, String, Option<String>)> {
        let all = sources(index).into_iter();
        all.map(|it| {
            let why = it.review.as_ref().map(|review| review.why.clone());
            (it.how_many(), it.name, why)
        })
        .collect()
    }

    fn said(count: &str, name: &str, why: Option<&str>) -> (String, String, Option<String>) {
        (count.into(), name.into(), why.map(str::to_owned))
    }

    #[test]
    fn repositories_and_connectors_are_one_list_that_counts_whats_on() {
        let index = index(Picked::All, &[("plan", Standing::Off)]);
        let all = [
            said("2 of 2", "Acme/skills", None),
            said("0 of 1", "Linear", None),
        ];
        assert_eq!(says(&index), all);
        assert_eq!(sources(&index)[1].names(), "plan");
    }

    #[test]
    fn a_connector_is_there_as_soon_as_it_has_a_skill() {
        let mut index = index(Picked::All, &[]);
        let linear = Origin::Connector(linear(&index));
        assert_eq!(sources(&index).len(), 1);
        assert_eq!(source(&index, linear), None);
        let state = index.connectors.values_mut().next().unwrap();
        state.has_more_skills = true;
        let its = source(&index, linear).unwrap();
        assert!(its.has_more && its.how_many().is_empty());
    }

    #[test]
    fn what_needs_you_is_first_and_says_why() {
        let changed = Standing::Changed { since_ms: 1 };
        let skills = [("plan", Standing::On), ("triage", changed)];
        let mut index = index(Picked::All, &skills);
        let first = said("1 of 2", "Linear", Some("triage changed, so it's off"));
        assert_eq!(says(&index)[0], first);
        let its = source(&index, Origin::Connector(linear(&index))).unwrap();
        assert_eq!(its.urgent_first()[0].which.name(), "triage");
        assert_eq!(its.names(), "plan, triage");
        let review = its.review.unwrap();
        assert_eq!(review.first.unwrap().name(), "triage");

        let known = index.skills.get_mut(REPOSITORY).unwrap();
        known.changed = vec!["ship".into()];
        let its = &sources(&index)[0];
        let review = its.review.as_ref().unwrap();
        assert_eq!(
            review.why,
            "ship has a new version. The old one is still on"
        );
        assert_eq!(review.first, None, "its page shows what's new");
        assert_eq!(its.skills[0].newer, Some(Newer::Changed));
        let nothing_on = Skills::default();
        index.state.skills.insert(REPOSITORY.into(), nothing_on);
        let its = source(&index, its.origin).unwrap();
        assert_eq!(its.review, None, "nobody uses it");
    }

    #[test]
    fn a_connectors_new_version_waits_while_the_old_one_stays_on() {
        let skills = [("plan", Standing::On), ("triage", Standing::On)];
        let mut index = index(Picked::All, &skills);
        let linear = Origin::Connector(linear(&index));
        let state = index.connectors.values_mut().next().unwrap();
        state.skills[1].newer_ms = Some(1);
        let its = source(&index, linear).unwrap();
        assert_eq!(its.how_many(), "2 of 2");
        let triage = its.urgent_first()[0];
        assert!(triage.is_on && triage.has_its_own_review());
        assert_eq!((triage.newer, triage.why), (Some(Newer::Changed), None));
        let review = its.review.clone().unwrap();
        let why = "triage has a new version. The old one is still on";
        assert_eq!(review.why, why);
        assert_eq!(review.first.as_ref(), Some(&triage.which));
        let Some(Turn::Connector(update)) = triage.turned_on() else {
            panic!("it can be updated");
        };
        assert_eq!(update.agreed_to.as_deref(), Some("what's in triage"));
    }

    #[test]
    fn a_new_version_says_what_it_does_to_each_skill() {
        let mut index = index(Picked::All, &[]);
        let mut says = |changed: &[&str], gone: &[&str]| {
            let known = index.skills.get_mut(REPOSITORY).unwrap();
            let owned = |all: &[&str]| all.iter().map(|its| (*its).to_owned()).collect();
            (known.changed, known.gone) = (owned(changed), owned(gone));
            sources(&index)[0].review.clone().unwrap().why
        };
        for (changed, gone, why) in [
            (&["lint"][..], &[][..], "lint is new, and not on yet"),
            (&["a", "b"], &[], "2 skills are new, and not on yet"),
            (
                &["ship"],
                &["ship"],
                "ship isn't in the new version. The old one is still on",
            ),
            (
                &["ship", "test"],
                &[],
                "2 skills have new versions. The old ones are still on",
            ),
            (
                &["lint", "ship"],
                &[],
                "2 skills changed. What was on still is",
            ),
        ] {
            assert_eq!(says(changed, gone), why);
        }
    }

    #[test]
    fn what_agents_want_is_opened_in_the_order_they_asked() {
        let skills = [("plan", Standing::Off), ("triage", Standing::Off)];
        let mut index = index(Picked::default(), &skills);
        let whose = SkillsFrom::Connector(linear(&index));
        for (which, at_ms) in [("triage", 5), ("plan", 6)] {
            let uri = format!("skill://{which}/SKILL.md");
            index.state.asks_for_skill(whose.clone(), &uri, at_ms);
        }
        let from = SkillsFrom::Repository(REPOSITORY.into());
        index.state.asks_for_skill(from, "ship", 7);
        let all = [
            said("0 of 2", "Acme/skills", Some("An agent wants ship")),
            said("0 of 2", "Linear", Some("Agents want 2 skills")),
        ];
        assert_eq!(says(&index), all);
        let its = source(&index, Origin::Connector(linear(&index))).unwrap();
        assert_eq!(its.review.unwrap().first.unwrap().name(), "triage");

        let ship = sources(&index)[0].wanted()[0].clone();
        let Some(Turn::Repository(no)) = ship.left_off() else {
            panic!("it's from a repository");
        };
        index.state.show(&no, 8).unwrap();
        let first = said("0 of 2", "Linear", Some("Agents want 2 skills"));
        assert_eq!(says(&index)[0], first);
    }

    #[test]
    fn a_switch_says_yes_to_exactly_whats_listed() {
        let changed = Standing::Changed { since_ms: 1 };
        let skills = [
            ("a", Standing::On),
            ("b", changed),
            ("c", Standing::Off),
            ("d", Standing::CantBeUsed),
        ];
        let index = index(Picked::All, &skills);
        let its = source(&index, Origin::Connector(linear(&index))).unwrap();
        let agreed = its.skills.iter().map(|skill| match skill.switched(&index) {
            Some(Turn::Connector(turn)) => turn.agreed_to,
            _ => panic!("it's from a connector"),
        });
        let yes = |name: &str| Some(format!("what's in {name}"));
        assert_eq!(
            agreed.collect::<Vec<_>>(),
            [None, yes("b"), yes("c"), yes("d")]
        );
        assert!(!its.skills[3].can_be_used);
    }
}
