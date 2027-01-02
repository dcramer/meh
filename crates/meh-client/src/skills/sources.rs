#[cfg(test)]
mod tests;

use super::details::Which;
use crate::{
    connectors::{self, limited_to},
    extensions::icon_of,
    formatting::{ago, count, sentence},
    project_page::Icon,
};
use meh_link::{
    api::{
        Index,
        skill_sources::{Review, SetSkills, SkillIsNow, SkillSource, SourceSkill, ToReview},
    },
    shared::{SkillOrigin, SourceHash, ToolOwner},
};
use std::collections::{BTreeMap, BTreeSet};

const MOST_NAMED: usize = 20;
const NO_ACCOUNT: &str = "git on the gateway's computer can't read it, and GitHub isn't signed in to an account that can";
const CANT_BE_USED: &str = "Unavailable: its connector doesn't list the skill's files";

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub is: SkillSource,
    pub icon: Icon,
    pub only_for: Option<String>,
    pub is_reading: bool,
    pub is_checking: bool,
    pub trouble: Option<String>,
    pub checked_ms: Option<u64>,
}

fn skills(many: u64) -> String {
    count(many, "skill")
}

pub fn says(skill: &SourceSkill) -> Option<String> {
    let is_on = skill.is == SkillIsNow::On;
    if let (None, Some(why)) = (&skill.review, &skill.held_up_by) {
        let what = match is_on {
            true => "Update pending",
            false => "Waiting",
        };
        return Some(format!("{what}: {why}"));
    }
    let words = match &skill.review {
        Some(Review::Again { because }) if is_on => {
            return Some(format!("Couldn't update: {because}"));
        }
        Some(Review::Again { because }) => return Some(format!("Not turned on: {because}")),
        Some(Review::Wanted { .. }) => "An agent requested this",
        Some(Review::HasChanged) if is_on => {
            "New version available. The current version is still on"
        }
        Some(Review::HasChanged) => "New version available",
        Some(Review::IsNew) => "New, not turned on",
        Some(Review::Other) => "Needs review",
        None if skill.is_updating => "Downloading update",
        None => match skill.is {
            SkillIsNow::Coming => "Downloading",
            SkillIsNow::CantBeUsed => CANT_BE_USED,
            _ if skill.is_gone => "Removed from the source. Your copy is still on",
            _ => return None,
        },
    };
    Some(words.to_owned())
}

impl Source {
    pub fn source_mark(&self) -> SourceHash {
        self.is.from.as_mark()
    }

    pub fn repository(&self) -> Option<&str> {
        match &self.is.from {
            SkillOrigin::Repository(repository) => Some(repository),
            SkillOrigin::Connector(_) => None,
        }
    }

    pub fn page(&self) -> Option<String> {
        self.repository()?;
        Some(format!("https://github.com/{}", self.is.name))
    }

    pub fn how_many(&self) -> String {
        match self.is.skills.len() {
            0 => String::new(),
            all => format!("{} of {all}", self.is.how_many_on()),
        }
    }

    pub fn names(&self) -> String {
        let mut skills: Vec<_> = self.is.skills.iter().collect();
        skills.sort_by_key(|skill| skill.is != SkillIsNow::On);
        let names = skills.iter().map(|skill| &*skill.name);
        names.take(MOST_NAMED).collect::<Vec<_>>().join(", ")
    }

    pub fn which(&self, id: &str) -> Which {
        let name = self.is.skill(id).map_or(id, |skill| &skill.name);
        Which::Shared {
            from: self.is.from.clone(),
            id: id.to_owned(),
            name: name.to_owned(),
        }
    }

    pub fn first(&self) -> Option<Which> {
        let review = self.is.review.as_ref()?;
        Some(self.which(&review.first))
    }

    pub fn why(&self) -> Option<String> {
        let ToReview { is, first, count } = self.is.review.as_ref()?;
        let its = self.is.skill(first);
        let name = its.map_or(&**first, |skill| &skill.name);
        let is_on = its.is_some_and(|skill| skill.is == SkillIsNow::On);
        let one = |words: &str| format!("{name} {words}");
        let several = |words: &str| format!("{} {words}", skills(*count));
        Some(match (is, *count) {
            (Review::Again { because }, ..=1) if is_on => {
                one(&format!("couldn't be updated: {because}"))
            }
            (Review::Again { because }, ..=1) => one(&format!("isn't turned on: {because}")),
            (Review::Again { .. }, _) => several("need another review"),
            (Review::Wanted { .. }, ..=1) => format!("An agent requested {name}"),
            (Review::Wanted { .. }, _) => format!("Agents requested {}", skills(*count)),
            (Review::HasChanged, ..=1) => one("has a new version. The current version is still on"),
            (Review::HasChanged, _) => {
                several("have new versions. The current versions are still on")
            }
            (Review::IsNew, ..=1) => one("is new and not turned on"),
            (Review::IsNew, _) => several("are new and not turned on"),
            (Review::Other, ..=1) => one("needs a review"),
            (Review::Other, _) => several("need a review"),
        })
    }

    pub fn in_the_bell(&self) -> Option<String> {
        let ToReview { is, first, count } = self.is.review.as_ref()?;
        let from = &self.is.name;
        let name = self.is.skill(first).map_or(&**first, |skill| &skill.name);
        let one = |words: &str| format!("{name} from {from} {words}");
        let several = |words: &str| format!("{} from {from} {words}", skills(*count));
        Some(match (is, *count) {
            (Review::Again { .. } | Review::Other, ..=1) => one("needs another review"),
            (Review::Again { .. } | Review::Other, _) => several("need another review"),
            (Review::Wanted { .. }, ..=1) => format!("An agent requested {name} from {from}"),
            (Review::Wanted { .. }, _) => {
                format!("Agents requested {} from {from}", skills(*count))
            }
            (Review::HasChanged, ..=1) => one("has a new version"),
            (Review::HasChanged, _) => several("have new versions"),
            (Review::IsNew, ..=1) => one("is new"),
            (Review::IsNew, _) => several("are new"),
        })
    }

    pub fn turns(&self, id: &str, on: bool) -> Option<SetSkills> {
        let its = self.is.skill(id)?;
        let (mut yes, mut off) = (BTreeMap::new(), BTreeSet::new());
        match on {
            true => drop(yes.insert(id.to_owned(), its.sum.clone()?)),
            false => drop(off.insert(id.to_owned())),
        }
        let from = self.is.from.clone();
        Some(SetSkills { from, yes, off })
    }

    pub fn waits(&self) -> Vec<&SourceSkill> {
        let can_come = |skill: &&SourceSkill| {
            matches!(skill.review, Some(Review::HasChanged | Review::IsNew)) && skill.sum.is_some()
        };
        self.is.skills.iter().filter(can_come).collect()
    }

    pub fn approves_all(&self) -> SetSkills {
        let yes = self.waits().into_iter();
        let yes = yes.filter_map(|skill| Some((skill.id.clone(), skill.sum.clone()?)));
        SetSkills {
            from: self.is.from.clone(),
            yes: yes.collect(),
            off: BTreeSet::new(),
        }
    }

    pub fn state(&self) -> Option<String> {
        if self.is_reading {
            return None;
        }
        let trouble = self.trouble.as_deref().map(sentence);
        let state = trouble.or_else(|| self.why());
        Some(state.unwrap_or_else(|| "Up to date".to_owned()))
    }

    pub fn checked(&self, now: u64) -> Option<String> {
        self.checked_ms
            .map(|at| format!("Checked {}", ago(at, now)))
    }
}

fn shown(index: &Index, is: SkillSource) -> Option<Source> {
    match is.from.clone() {
        SkillOrigin::Repository(repository) => {
            let its = index.state.skills.get(&repository)?;
            let look = index.look_at_skills_of(&repository);
            Some(Source {
                icon: Icon::Of(crate::icons::SKILL),
                only_for: its.group.clone(),
                is_reading: is.skills.is_empty()
                    && look.last_ms.is_none()
                    && look.trouble.is_none(),
                is_checking: look.since_ms.is_some() && look.is_asked,
                trouble: look
                    .trouble
                    .or_else(|| is.lacks_its_account.then(|| NO_ACCOUNT.to_owned())),
                checked_ms: look.last_ms,
                is,
            })
        }
        SkillOrigin::Connector(whose) => {
            let used_in = index.state.used_in(whose)?;
            let is_on = match whose {
                ToolOwner::Connector(_) => true,
                ToolOwner::Extension(id) => index.state.has_on(id.as_str()),
            };
            is_on.then(|| Source {
                icon: match whose {
                    ToolOwner::Connector(_) => {
                        let state = connectors::state(index, whose);
                        Icon::Site(state.and_then(|state| state.site.clone()))
                    }
                    ToolOwner::Extension(id) => Icon::Extension(icon_of(&index.state, id.as_str())),
                },
                only_for: limited_to(&index.state, used_in),
                is_reading: false,
                is_checking: connectors::state(index, whose).is_some_and(|its| its.is_being_tried),
                trouble: None,
                checked_ms: None,
                is,
            })
        }
    }
}

fn just_added(index: &Index) -> impl Iterator<Item = SkillSource> {
    let added = index.state.skills.keys().cloned();
    let added = added.map(|repository| (SkillOrigin::Repository(repository.clone()), repository));
    let added = added.filter(|(from, _)| index.skill_source(from).is_none());
    added.map(|(from, name)| SkillSource {
        from,
        name,
        is_trusted: false,
        takes_all: false,
        skills: vec![],
        has_more: false,
        review: None,
        waits_since_ms: 0,
        lacks_its_account: false,
    })
}

pub fn sources(index: &Index) -> Vec<Source> {
    let all = index.skill_sources.iter().cloned();
    let all = all.chain(just_added(index));
    all.filter_map(|its| shown(index, its)).collect()
}

pub fn source(index: &Index, from: &SkillOrigin) -> Option<Source> {
    let known = index.skill_source(from).cloned();
    let its = known.or_else(|| just_added(index).find(|its| its.from == *from));
    shown(index, its?)
}

pub fn marked(index: &Index, mark: SourceHash) -> Option<Source> {
    let mut all = index.skill_sources.iter().cloned().chain(just_added(index));
    shown(index, all.find(|its| its.from.as_mark() == mark)?)
}

pub fn last_checked(all: &[Source], now: u64) -> Option<String> {
    let first = all.iter().filter(|its| its.checked_ms.is_some());
    first.min_by_key(|its| its.checked_ms)?.checked(now)
}
