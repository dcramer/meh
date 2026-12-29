use super::{
    State,
    adding::{
        AddSkills, RequestedRepository, RequestedVersion, full_name, joined, says_theyre_coming,
        says_theyre_on, sentences,
    },
    from_github::{self, Opened, Unusable},
    is_as_it_says,
    model::{CAN_CHANGE, Source},
    polling,
    reading::copy_to_request,
    refused,
};
use crate::{
    Result, View,
    shared::{
        error,
        github::Visited,
        permissions::{AnyAction, AskedBy, Leads, Look, Outcome},
        repositories::source_of,
    },
};
use meh_daemon_common::git_credentials::CredentialSource;
use meh_daemon_common::packs::{copy::Copy, listed::Version};
use meh_link::{
    api::{background_jobs::JobStatus, skill_sources::SkillIsNow},
    shared::SkillOrigin,
    text_sanitize::on_one_line,
};
use meh_proto::{
    id::ProjectId,
    skills::{Sought, Which, pack_name, repository_of},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MOST_AT_ONCE: usize = 20;
const MOST_LISTED: usize = 100;
const SAY_WHICH: &str = "say which skills, the repository they're from, or both";
const ONE_PLACE_AT_A_TIME: &str =
    "those are from several places. Ask for the skills of one place at a time";
const ISNT_A_REPOSITORY: &str = "that isn't a repository on GitHub, such as acme/skills";
const ANOTHER_ACCOUNT: &str = "can't be read with the account that's signed in to GitHub, or with git on the gateway's computer. The person can change that under Settings > Extensions";
const CANT_BE_READ: &str = "can't be read from here. The person sees why under Settings > Skills";
const IS_BEING_READ: &str = "is still being read. Try again in a minute";

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Names {
    One(String),
    Several(Vec<String>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillsWanted {
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    skills: Option<Names>,
}

pub enum SkillsFound {
    Leads(Leads),
    CanTurnOn(Box<SkillsToTurnOn>),
    IsntListed(String),
}

pub struct SkillsToTurnOn {
    from: SkillOrigin,
    mark: String,
    repository: RequestedRepository,
    skills: BTreeMap<String, Version>,
    copies: BTreeMap<String, Copy>,
}

pub struct VisitedSkills {
    repository: RequestedRepository,
    opened: std::result::Result<Opened, String>,
}

struct NamedSkill<'a> {
    source: Option<&'a str>,
    name: &'a str,
}

enum Place {
    Listed(String),
    IsntListed(String),
}

struct Offered<'a> {
    from: &'a SkillOrigin,
    source: Option<&'a Source>,
    skills: BTreeMap<&'a str, &'a Version>,
    has_more: bool,
    held_up: Option<&'a String>,
}

enum Choice {
    Leads(Leads),
    TurnsOn(BTreeMap<String, Version>),
}

pub(super) fn listed_names(names: impl IntoIterator<Item = String>) -> String {
    let names: Vec<_> = names.into_iter().collect();
    match names.len().checked_sub(MOST_LISTED) {
        None | Some(0) => joined(&names),
        Some(more) => format!("{} and {more} more", names[..MOST_LISTED].join(", ")),
    }
}

fn is_same(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

impl<'a> Offered<'a> {
    fn of_listed(view: &'a View, from: &'a SkillOrigin) -> Option<Self> {
        let state = view.mine::<State>();
        let source = &**state.sources.get(from)?;
        let now = source.listed.iter().flat_map(|its| &its.skills);
        let mut skills: BTreeMap<_, _> = now.map(|(id, is)| (id.as_str(), is)).collect();
        for (id, entry) in &source.entries {
            let coming = entry.coming.as_ref().map(|its| &its.is);
            let known = source.given(id).or(coming);
            if let Some(is) = known {
                skills.entry(id).or_insert(is);
            }
        }
        Some(Self {
            from,
            source: Some(source),
            skills,
            has_more: source.listed.as_ref().is_some_and(|its| its.has_more),
            held_up: state.held_up.get(from),
        })
    }

    fn of_visited(from: &'a SkillOrigin, opened: &'a Opened) -> Self {
        let skills = opened.listed.skills.iter();
        Self {
            from,
            source: None,
            skills: skills.map(|(id, is)| (id.as_str(), is)).collect(),
            has_more: opened.listed.has_more,
            held_up: None,
        }
    }

    fn is(&self, id: &str) -> SkillIsNow {
        let can_change = self.skills.get(id).is_some_and(|its| its.can_change());
        match self.source {
            Some(source) => source.is_now(id),
            None if can_change => SkillIsNow::CantBeUsed,
            None => SkillIsNow::Off,
        }
    }

    fn called(&self, name: &str) -> Option<&'a str> {
        let mut all = self.skills.iter();
        let exact = all.find(|(_, its)| its.name == name);
        let mut all = self.skills.iter();
        let found = exact.or_else(|| all.find(|(_, its)| is_same(&its.name, name)));
        found.map(|(id, _)| *id)
    }

    fn name(&self, id: &str) -> String {
        on_one_line(self.skills.get(id).map_or(id, |its| &its.name))
    }

    fn names(&self, ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut names: Vec<_> = ids.into_iter().map(|id| self.name(id)).collect();
        names.sort();
        names
    }

    fn there_are(&self) -> String {
        if self.skills.is_empty() {
            return String::new();
        }
        let more = match self.has_more {
            true => ", and there may be more",
            false => "",
        };
        let names = listed_names(self.names(self.skills.keys().copied()));
        format!(". There's {names}{more}")
    }

    fn says_what_is_on(&self, on: &[&'a str], coming: &[&'a str]) -> Leads {
        let mut says = vec![];
        if !on.is_empty() {
            let names = self.names(on.iter().copied()).into_iter();
            let names: Vec<_> = names.map(|its| full_name(self.from, &its)).collect();
            says.push(says_theyre_on(&names));
        }
        if !coming.is_empty() {
            let names = says_theyre_coming(&self.names(coming.iter().copied()));
            let why = self.held_up.map(|why| format!(". Because: {why}"));
            says.push(format!("{names}{}", why.unwrap_or_default()));
        }
        Leads::IsDone(Outcome {
            says: sentences(says),
            renews_agent: false,
            awaits: None,
        })
    }

    fn choose(&self, names: &[&str]) -> Result<Choice> {
        let from = self.from;
        let ids: BTreeSet<_> = match names {
            [] => self.skills.keys().copied().collect(),
            names => {
                let missing = names.iter().filter(|its| self.called(its).is_none());
                let missing: Vec<_> = missing.map(|its| on_one_line(its)).collect();
                if !missing.is_empty() {
                    let (names, there) = (joined(&missing), self.there_are());
                    return Err(refused(format!(
                        "{from} has no skill called {names}{there}"
                    )));
                }
                names.iter().filter_map(|its| self.called(its)).collect()
            }
        };
        let which = |is: SkillIsNow| {
            let its = ids.iter().copied().filter(move |id| self.is(id) == is);
            its.collect::<Vec<_>>()
        };
        let (on, coming) = (which(SkillIsNow::On), which(SkillIsNow::Coming));
        let (off, unusable) = (which(SkillIsNow::Off), which(SkillIsNow::CantBeUsed));
        let is_unusable = !unusable.is_empty() && (!names.is_empty() || off.is_empty());
        if is_unusable && (!names.is_empty() || (on.is_empty() && coming.is_empty())) {
            let names = listed_names(self.names(unusable));
            return Err(refused(format!("{names} can't be used: {CAN_CHANGE}")));
        }
        if off.is_empty() && on.is_empty() && coming.is_empty() {
            return Err(refused(format!("{from} has no skills")));
        }
        if off.is_empty() {
            return Ok(Choice::Leads(self.says_what_is_on(&on, &coming)));
        }
        if off.len() > MOST_AT_ONCE {
            let (count, names) = (off.len(), listed_names(self.names(off)));
            return Ok(Choice::Leads(Leads::Answers(format!(
                "{from} has {count} skills that are off: {names}. Ask the person which ones they \
                 want, and call this again with those as skills, at most {MOST_AT_ONCE} at once."
            ))));
        }
        let versions = off.into_iter().filter_map(|id| {
            let is = *self.skills.get(id)?;
            Some((id.to_owned(), is.clone()))
        });
        Ok(Choice::TurnsOn(versions.collect()))
    }
}

fn visible(view: &View, by: AskedBy) -> Vec<SkillOrigin> {
    let all = view.index().state.skills_for(by.project);
    all.map(|its| SkillOrigin::Repository(its.to_owned()))
        .collect()
}

fn why_unreadable(view: &View, from: &SkillOrigin) -> Option<&'static str> {
    let source = view.mine::<State>().sources.get(from);
    let is_known = source.is_some_and(|its| its.listed.is_some());
    let lacks_its_account = source.is_some_and(|its| {
        let is_its = its.at.is_none() || is_as_it_says(view, from, its);
        its.lacks_its_account(&view.index().github) || !is_its
    });
    let job = view.index().work.get(&polling::key(from));
    let trouble = job.and_then(|JobStatus { trouble, .. }| trouble.as_ref());
    match () {
        () if lacks_its_account => Some(ANOTHER_ACCOUNT),
        () if is_known => None,
        () if trouble.is_some() => Some(CANT_BE_READ),
        () => Some(IS_BEING_READ),
    }
}

fn place_of(view: &View, by: AskedBy, text: &str) -> Result<Place> {
    let labels = view.index().state.skill_sources();
    let sources = &view.mine::<State>().sources;
    let repository = repository_of(text);
    for from in visible(view, by) {
        let SkillOrigin::Repository(listed) = &from else {
            continue;
        };
        let at = sources.get(&from).and_then(|its| its.at.as_ref());
        let is_it = match &repository {
            Some(asked) => asked == listed || at.is_some_and(|at| is_same(&at.name, asked)),
            None => labels.get(listed.as_str()) == Some(&pack_name(text)),
        };
        if is_it {
            return Ok(Place::Listed(listed.clone()));
        }
    }
    let repository = repository.ok_or_else(|| refused(ISNT_A_REPOSITORY))?;
    Ok(Place::IsntListed(repository))
}

impl Place {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Listed(one), Self::Listed(other))
            | (Self::IsntListed(one), Self::IsntListed(other)) => one == other,
            _ => false,
        }
    }
}

impl SkillsWanted {
    fn named(&self) -> Result<Vec<NamedSkill<'_>>> {
        let names = match &self.skills {
            None => &[],
            Some(Names::One(name)) => std::slice::from_ref(name),
            Some(Names::Several(names)) => names.as_slice(),
        };
        let names: BTreeSet<_> = names.iter().map(|its| its.trim()).collect();
        let names = names.into_iter().filter(|its| !its.is_empty());
        let names = names.map(|its| {
            let Sought { source, which } = Sought::from(its);
            let (Which::Name(name) | Which::Address(name)) = which;
            NamedSkill { source, name }
        });
        let names: Vec<_> = names.collect();
        match names.len() > MOST_AT_ONCE {
            true => Err(refused(format!("ask for {MOST_AT_ONCE} skills at most"))),
            false => Ok(names),
        }
    }

    fn place(&self, view: &View, by: AskedBy, names: &[NamedSkill]) -> Result<Option<Place>> {
        let from = self.from.as_deref().map(str::trim);
        let from = from.filter(|its| !its.is_empty());
        let mut place = from.map(|its| place_of(view, by, its)).transpose()?;
        let sources: BTreeSet<_> = names.iter().map(|its| its.source).collect();
        if place.is_none() && sources.len() > 1 {
            return Err(refused(ONE_PLACE_AT_A_TIME));
        }
        for source in sources.into_iter().flatten() {
            let its = place_of(view, by, source)?;
            match &place {
                Some(place) if !place.is_same(&its) => return Err(refused(ONE_PLACE_AT_A_TIME)),
                Some(_) => {}
                None => place = Some(its),
            }
        }
        Ok(place)
    }

    pub fn find(&self, view: &View, by: AskedBy) -> Result<SkillsFound> {
        let named = self.named()?;
        let place = self.place(view, by, &named)?;
        let names: Vec<_> = named.iter().map(|its| its.name).collect();
        match place {
            Some(Place::Listed(repository)) => {
                in_listed(view, &SkillOrigin::Repository(repository), &names)
            }
            Some(Place::IsntListed(repository)) => Ok(SkillsFound::IsntListed(repository)),
            None if names.is_empty() => Err(refused(SAY_WHICH)),
            None => everywhere(view, by, &names),
        }
    }

    pub fn choose(&self, listed_as: &str, visited: VisitedSkills) -> Result<SkillsFound> {
        let VisitedSkills { repository, opened } = visited;
        let opened = opened.map_err(|why| {
            refused(format!(
                "nothing from {listed_as} can be turned on, because {why}"
            ))
        })?;
        let from = SkillOrigin::Repository(listed_as.to_owned());
        let named = self.named()?;
        let names: Vec<_> = named.iter().map(|its| its.name).collect();
        let skills = match Offered::of_visited(&from, &opened).choose(&names)? {
            Choice::Leads(leads) => return Ok(SkillsFound::Leads(leads)),
            Choice::TurnsOn(skills) => skills,
        };
        let mut copies = opened.copies;
        copies.retain(|id, _| skills.contains_key(id));
        Ok(SkillsFound::CanTurnOn(Box::new(SkillsToTurnOn {
            mark: repository.id.to_string(),
            from,
            repository,
            skills,
            copies,
        })))
    }
}

fn in_listed(view: &View, from: &SkillOrigin, names: &[&str]) -> Result<SkillsFound> {
    if let Some(why) = why_unreadable(view, from) {
        return Err(refused(format!("{from} {why}")));
    }
    let source = view.mine::<State>().sources.get(from);
    let its = source.and_then(|its| Some((its, its.at.as_ref()?)));
    let its = its.zip(Offered::of_listed(view, from));
    let ((source, at), offered) = its.ok_or_else(|| refused(format!("{from} {IS_BEING_READ}")))?;
    Ok(match offered.choose(names)? {
        Choice::Leads(leads) => SkillsFound::Leads(leads),
        Choice::TurnsOn(skills) => SkillsFound::CanTurnOn(Box::new(SkillsToTurnOn {
            from: from.clone(),
            mark: source.mark.clone(),
            repository: RequestedRepository {
                id: at.id,
                name: at.name.clone(),
                commit: at.commit.clone(),
                is_private: at.is_private,
                is_public: source_of(view, &from.to_string(), &at.name)?
                    == Some(CredentialSource::Anonymous),
            },
            skills,
            copies: BTreeMap::new(),
        })),
    })
}

fn everywhere(view: &View, by: AskedBy, names: &[&str]) -> Result<SkillsFound> {
    let mut all = visible(view, by);
    all.retain(|from| why_unreadable(view, from).is_none());
    let offered: Vec<_> = all
        .iter()
        .filter_map(|from| Offered::of_listed(view, from))
        .collect();
    let has = |its: &&Offered| names.iter().all(|name| its.called(name).is_some());
    let with_all: Vec<_> = offered.iter().filter(has).collect();
    let quoted: Vec<_> = names.iter().map(|its| on_one_line(its)).collect();
    if let [only] = with_all[..] {
        return in_listed(view, only.from, names);
    }
    if !with_all.is_empty() {
        let places: Vec<_> = with_all.iter().map(|its| its.from.to_string()).collect();
        let is = if quoted.len() == 1 { "is" } else { "are" };
        return Ok(SkillsFound::Leads(Leads::Answers(format!(
            "{} {is} in several places: {}. Ask the person which one they mean, and call this \
             again with it as from.",
            joined(&quoted),
            listed_names(places)
        ))));
    }
    let is_somewhere = |name: &&&str| offered.iter().any(|its| its.called(name).is_some());
    let missing = names.iter().filter(|name| !is_somewhere(name));
    let missing: Vec<_> = missing.map(|its| on_one_line(its)).collect();
    if missing.is_empty() {
        return Err(refused(ONE_PLACE_AT_A_TIME));
    }
    let there = offered.iter().flat_map(|its| {
        let names = its.names(its.skills.keys().copied()).into_iter();
        names.map(|name| full_name(its.from, &name))
    });
    let there = listed_names(there);
    let there = match there.is_empty() {
        true => there,
        false => format!(". There's {there}"),
    };
    Err(refused(format!(
        "no source they have here has a skill called {}. If it's in another repository, give that \
         as from, such as acme/skills{there}",
        joined(&missing)
    )))
}

impl VisitedSkills {
    pub async fn read(
        listed_as: &str,
        Visited { known, clone, .. }: &Visited,
    ) -> error::Result<Self> {
        let opened = match from_github::read(clone, listed_as, &known.commit).await {
            Ok(opened) => Ok(opened),
            Err(Unusable::HasNone(why) | Unusable::AsLongAsItsThis(why)) => Err(why),
            Err(Unusable::ForNow(error) | Unusable::CantSee(error)) => return Err(error),
        };
        Ok(Self {
            repository: RequestedRepository {
                id: known.id,
                name: known.name.clone(),
                commit: known.commit.clone(),
                is_private: false,
                is_public: true,
            },
            opened,
        })
    }
}

impl SkillsToTurnOn {
    pub fn any_from_there(&self, asked_in: ProjectId) -> AnyAction {
        AddSkills::any_from(&self.from.to_string(), asked_in)
    }

    pub async fn asks(self, look: &Look, by: AskedBy) -> Result<Leads> {
        let Self {
            from,
            mark,
            repository,
            skills: versions,
            mut copies,
        } = self;
        let mut files = look.skill_files(by.thread)?;
        let mut skills = BTreeMap::new();
        for (id, is) in versions {
            let is_new = files.needs(&is.sum)?;
            let copy = match copies.remove(&id) {
                Some(copy) => copy,
                None => {
                    let its = (from.clone(), id.clone(), is.clone(), mark.clone());
                    look.copy_of_a_skill(|gateway| copy_to_request(gateway, its))
                        .await?
                }
            };
            let sum = is.sum.clone();
            let checks = move || (RequestedVersion::of(is, &copy), copy);
            let checked = meh_telemetry::blocking(checks).await;
            let (version, copy) = checked.map_err(|why| refused(why.to_string()))?;
            if is_new {
                files = files.with(sum, copy).await?;
            }
            skills.insert(id, version);
        }
        let action = AddSkills::new((from, mark), Some(repository), by.project, skills);
        Ok(Leads::Asks(
            AnyAction::new(&action).with_skills(files.written()),
        ))
    }
}

pub fn listed_for_agents(view: &View, by: AskedBy) -> Vec<Value> {
    let mut all = vec![];
    for from in visible(view, by) {
        if let Some(why) = why_unreadable(view, &from) {
            all.push(json!({"from": from, "state": why}));
            continue;
        }
        let Some(offered) = Offered::of_listed(view, &from) else {
            continue;
        };
        for id in offered.skills.keys() {
            let state = match offered.is(id) {
                SkillIsNow::On => "on".to_owned(),
                SkillIsNow::Coming => "approved, but its files aren't there yet".to_owned(),
                SkillIsNow::CantBeUsed => format!("can't be used: {CAN_CHANGE}"),
                SkillIsNow::Off => "off".to_owned(),
            };
            all.push(json!({"name": offered.name(id), "from": from, "state": state}));
        }
    }
    all
}
