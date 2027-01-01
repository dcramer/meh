use super::{
    State,
    adding::{
        AddSkills, RequestedRepository, RequestedVersion, full_name, joined, says_theyre_coming,
        says_theyre_on, sentences, would_replace,
    },
    distribution::project_uses_source,
    from_github::{self, Opened, Unusable},
    is_as_it_says,
    model::{AtGitHub, CAN_CHANGE, Source},
    polling,
    reading::copy_to_request,
    refused,
};
use crate::{
    Result, View,
    shared::{
        error,
        github::Visited,
        permissions::{AnyAction, AskedBy, Leads, Look, Outcome, sentence},
        repositories::source_of,
        space_coverage::add_coverage,
    },
};
use meh_daemon_common::git_credentials::CredentialSource;
use meh_daemon_common::{
    mcp_servers::skill_sources::{list_skill_sources, strip_mcp_suffix},
    packs::{copy::Copy, listed::Version},
};
use meh_link::{
    api::{background_jobs::JobStatus, skill_sources::SkillIsNow},
    legacy_chats::as_project,
    placement::NOT_IN_A_PROJECT,
    shared::{SkillOrigin, State as Settings},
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
const ISNT_A_REPOSITORY: &str =
    "that's neither a repository on GitHub, such as acme/skills, nor a connector of this project";
const ANOTHER_ACCOUNT: &str = "can't be read with the account that's signed in to GitHub, or with git on the gateway's computer. The person can change that under Settings > Extensions";
const CANT_BE_READ: &str = "can't be read from here. The person sees why under Settings > Skills";
const NEEDS_A_SIGN_IN: &str =
    "can't be read until the person signs in to it, in Settings under Connectors";
const HAS_LISTED_NONE: &str = "hasn't listed any skills yet";
const MAY_HAVE_MORE: &str = ", and there may be more";
const LISTED_A_PART: &str = "It didn't list all of its skills, so there may be more";
const CONNECTOR_CANT_SEND: &str = "the files of its skills can't be read now, so the person wasn't asked. They see why under Settings > Skills";
const SEES_WHY: &str = "The person sees why under Settings > Skills";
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
    called: String,
    mark: String,
    repository: Option<RequestedRepository>,
    skills: BTreeMap<String, Version>,
    note: String,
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

struct VisibleSource {
    from: SkillOrigin,
    label: String,
    is_signed_out: bool,
}

enum Place {
    Listed(VisibleSource),
    IsntListed(String),
}

struct Offered<'a> {
    called: String,
    source: Option<&'a Source>,
    skills: BTreeMap<&'a str, &'a Version>,
    has_more: bool,
    held_up: Option<String>,
}

enum Choice {
    Leads(Leads),
    TurnsOn {
        skills: BTreeMap<String, Version>,
        note: String,
    },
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
    fn of_listed(view: &'a View, its: &'a VisibleSource) -> Option<Self> {
        let from = &its.from;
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
            called: its.called(),
            source: Some(source),
            skills,
            has_more: source.listed.as_ref().is_some_and(|its| its.has_more),
            held_up: state.held_up.get(from).map(|why| match from {
                SkillOrigin::Repository(_) => format!("Because: {why}"),
                SkillOrigin::Connector(_) => SEES_WHY.to_owned(),
            }),
        })
    }

    fn of_visited(listed_as: &str, opened: &'a Opened) -> Self {
        let skills = opened.listed.skills.iter();
        Self {
            called: listed_as.to_owned(),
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

    fn id_of(&self, name: &str) -> Option<&'a str> {
        if let Some((id, _)) = self.skills.get_key_value(name) {
            return Some(id);
        }
        let find = |is_it: &dyn Fn(&str) -> bool| {
            let mut ids = self.skills.keys().copied();
            let given = ids.find(|id| self.given(id).is_some_and(|its| is_it(&its.name)));
            let mut all = self.skills.iter();
            given.or_else(|| all.find(|(_, its)| is_it(&its.name)).map(|(id, _)| *id))
        };
        find(&|its| its == name).or_else(|| find(&|its| is_same(its, name)))
    }

    fn would_replace(&self, id: &str) -> bool {
        let is = self.source.zip(self.skills.get(id));
        is.is_some_and(|(source, is)| source.uses_name_for_another(id, &is.name))
    }

    fn given(&self, id: &str) -> Option<&'a Version> {
        self.source?.given(id)
    }

    fn name(&self, id: &str) -> String {
        let its = self.given(id).or_else(|| self.skills.get(id).copied());
        on_one_line(its.map_or(id, |its| &its.name))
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
        let more = if self.has_more { MAY_HAVE_MORE } else { "" };
        let names = listed_names(self.names(self.skills.keys().copied()));
        format!(". There's {names}{more}")
    }

    fn says_what_is_on(&self, on: &[&'a str], coming: &[&'a str]) -> Leads {
        let mut says = vec![];
        if !on.is_empty() {
            let names = self.names(on.iter().copied()).into_iter();
            let names: Vec<_> = names.map(|its| full_name(&self.called, &its)).collect();
            says.push(says_theyre_on(&names));
        }
        if !coming.is_empty() {
            let names = says_theyre_coming(&self.names(coming.iter().copied()));
            let why = self.held_up.as_ref().map(|why| format!(". {why}"));
            says.push(format!("{names}{}", why.unwrap_or_default()));
        }
        Leads::IsDone(Outcome {
            says: sentences(says),
            renews_agent: false,
            awaits: None,
        })
    }

    fn choose(&self, names: &[&str]) -> Result<Choice> {
        let from = &self.called;
        let ids: BTreeSet<_> = match names {
            [] => self.skills.keys().copied().collect(),
            names => {
                let missing = names.iter().filter(|its| self.id_of(its).is_none());
                let missing: Vec<_> = missing.map(|its| on_one_line(its)).collect();
                if !missing.is_empty() {
                    let (names, there) = (joined(&missing), self.there_are());
                    return Err(refused(format!(
                        "{from} has no skill called {names}{there}"
                    )));
                }
                names.iter().filter_map(|its| self.id_of(its)).collect()
            }
        };
        let which = |is: SkillIsNow| {
            let its = ids.iter().copied().filter(move |id| self.is(id) == is);
            its.collect::<Vec<_>>()
        };
        let (on, coming) = (which(SkillIsNow::On), which(SkillIsNow::Coming));
        let (mut off, unusable) = (which(SkillIsNow::Off), which(SkillIsNow::CantBeUsed));
        let replacing: Vec<_> = off.extract_if(.., |id| self.would_replace(id)).collect();
        if !names.is_empty() && !replacing.is_empty() {
            return Err(refused(would_replace(&joined(&self.names(replacing)))));
        }
        let is_unusable = !unusable.is_empty() && (!names.is_empty() || off.is_empty());
        if is_unusable && (!names.is_empty() || (on.is_empty() && coming.is_empty())) {
            let names = listed_names(self.names(unusable));
            return Err(refused(format!("{names} can't be used: {CAN_CHANGE}")));
        }
        if off.is_empty() && on.is_empty() && coming.is_empty() {
            let more = if self.has_more { MAY_HAVE_MORE } else { "" };
            return Err(refused(format!("{from} has no skills{more}")));
        }
        let mut left_out = vec![];
        if !unusable.is_empty() {
            let names = listed_names(self.names(unusable));
            left_out.push(format!(
                "This is left out, since its files can change at any time: {names}"
            ));
        }
        if !replacing.is_empty() {
            let names = listed_names(self.names(replacing));
            left_out.push(format!(
                "This is left out, since another of that name is on: {names}"
            ));
        }
        if names.is_empty() && self.has_more {
            left_out.push(LISTED_A_PART.to_owned());
        }
        if off.is_empty() {
            let mut leads = self.says_what_is_on(&on, &coming);
            if let Leads::IsDone(its) = &mut leads {
                for says in left_out {
                    its.says.push_str(". ");
                    its.says.push_str(&says);
                }
            }
            return Ok(Choice::Leads(leads));
        }
        if off.len() > MOST_AT_ONCE {
            let (count, names) = (off.len(), listed_names(self.names(off)));
            let more = if self.has_more { MAY_HAVE_MORE } else { "" };
            return Ok(Choice::Leads(Leads::Answers(format!(
                "{from} has {count} skills that are off: {names}{more}. Ask the person which ones they \
                 want, and call this again with those as skills, at most {MOST_AT_ONCE} at once."
            ))));
        }
        let mut note = vec![];
        if !names.is_empty()
            && (!on.is_empty() || !coming.is_empty())
            && let Leads::IsDone(its) = self.says_what_is_on(&on, &coming)
        {
            note.push(sentence(&its.says));
        }
        note.extend(left_out.iter().map(|its| sentence(its)));
        let versions = off.into_iter().filter_map(|id| {
            let is = *self.skills.get(id)?;
            Some((id.to_owned(), is.clone()))
        });
        Ok(Choice::TurnsOn {
            skills: versions.collect(),
            note: note.join(" "),
        })
    }
}

impl RequestedRepository {
    fn at_commit_of(self, skills: &BTreeMap<String, Version>) -> Self {
        let read = skills.values().find_map(|its| its.commit.clone());
        Self {
            commit: read.unwrap_or(self.commit),
            ..self
        }
    }
}

impl VisibleSource {
    fn called(&self) -> String {
        match &self.from {
            SkillOrigin::Repository(repository) => repository.clone(),
            SkillOrigin::Connector(_) => self.label.clone(),
        }
    }
}

fn visible(view: &View, by: AskedBy) -> Vec<VisibleSource> {
    let all = list_skill_sources(view.index(), by.target).into_iter();
    let all = all.map(|its| VisibleSource {
        is_signed_out: its.serving.is_some() && its.is_signed_out,
        from: its.from,
        label: its.label,
    });
    all.collect()
}

fn why_connector_is_unreadable(view: &View, its: &VisibleSource) -> Option<&'static str> {
    if its.is_signed_out {
        return Some(NEEDS_A_SIGN_IN);
    }
    let source = view.mine::<State>().sources.get(&its.from)?;
    let is_read = source.listed.is_some() && is_as_it_says(view, &its.from, source);
    (!is_read).then_some(HAS_LISTED_NONE)
}

fn why_unreadable(view: &View, its: &VisibleSource) -> Option<&'static str> {
    let from = &its.from;
    if matches!(from, SkillOrigin::Connector(_)) {
        return why_connector_is_unreadable(view, its);
    }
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
    let sources = &view.mine::<State>().sources;
    let repository = repository_of(text);
    let label = pack_name(text);
    let is_it = |its: &VisibleSource| match (&repository, &its.from) {
        (Some(asked), SkillOrigin::Repository(listed)) => {
            let at = sources.get(&its.from).and_then(|its| its.at.as_ref());
            asked == listed || at.is_some_and(|at| is_same(&at.name, asked))
        }
        (Some(_), SkillOrigin::Connector(_)) => false,
        (None, _) => its.label == label,
    };
    let mut all = visible(view, by);
    if let Some(at) = all.iter().position(is_it) {
        return Ok(Place::Listed(all.swap_remove(at)));
    }
    if let Some(repository) = repository {
        return Ok(Place::IsntListed(repository));
    }
    all.retain(|its| {
        let is_connector = matches!(its.from, SkillOrigin::Connector(_));
        is_connector && strip_mcp_suffix(&its.label) == strip_mcp_suffix(&label)
    });
    match all.len() {
        1 => Ok(Place::Listed(all.remove(0))),
        _ => Err(refused(ISNT_A_REPOSITORY)),
    }
}

impl Place {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Listed(one), Self::Listed(other)) => one.from == other.from,
            (Self::IsntListed(one), Self::IsntListed(other)) => one == other,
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
        if place.is_none() && sources.len() > 1 && sources.contains(&None) {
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
            Some(Place::Listed(its)) => in_listed(view, &its, &names),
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
        let named = self.named()?;
        let names: Vec<_> = named.iter().map(|its| its.name).collect();
        let (skills, note) = match Offered::of_visited(listed_as, &opened).choose(&names)? {
            Choice::Leads(leads) => return Ok(SkillsFound::Leads(leads)),
            Choice::TurnsOn { skills, note } => (skills, note),
        };
        let mut copies = opened.copies;
        copies.retain(|id, _| skills.contains_key(id));
        Ok(SkillsFound::CanTurnOn(Box::new(SkillsToTurnOn {
            from: SkillOrigin::Repository(listed_as.to_owned()),
            called: listed_as.to_owned(),
            mark: repository.id.to_string(),
            repository: Some(repository),
            skills,
            note,
            copies,
        })))
    }
}

fn repository_at(view: &View, listed: &str, at: &AtGitHub) -> Result<RequestedRepository> {
    let source = source_of(view, listed, &at.name)?;
    Ok(RequestedRepository {
        id: at.id,
        name: at.name.clone(),
        commit: at.commit.clone(),
        is_private: at.is_private,
        is_public: source == Some(CredentialSource::Anonymous),
    })
}

fn in_listed(view: &View, its: &VisibleSource, names: &[&str]) -> Result<SkillsFound> {
    let (from, called) = (&its.from, its.called());
    if let Some(why) = why_unreadable(view, its) {
        return Err(refused(format!("{called} {why}")));
    }
    let source = view.mine::<State>().sources.get(from);
    let known = source.zip(Offered::of_listed(view, its));
    let (source, offered) = known.ok_or_else(|| refused(format!("{called} has no skills")))?;
    let repository = match from {
        SkillOrigin::Connector(_) => None,
        SkillOrigin::Repository(listed) => {
            let at = source.at.as_ref();
            let at = at.ok_or_else(|| refused(format!("{called} {IS_BEING_READ}")))?;
            Some(repository_at(view, listed, at)?)
        }
    };
    Ok(match offered.choose(names)? {
        Choice::Leads(leads) => SkillsFound::Leads(leads),
        Choice::TurnsOn { skills, note } => SkillsFound::CanTurnOn(Box::new(SkillsToTurnOn {
            from: from.clone(),
            called,
            mark: source.mark.clone(),
            repository: repository.map(|its| its.at_commit_of(&skills)),
            skills,
            note,
            copies: BTreeMap::new(),
        })),
    })
}

fn everywhere(view: &View, by: AskedBy, names: &[&str]) -> Result<SkillsFound> {
    let mut all = visible(view, by);
    all.retain(|its| why_unreadable(view, its).is_none());
    let offered = all.iter();
    let offered = offered.filter_map(|its| Some((its, Offered::of_listed(view, its)?)));
    let offered: Vec<_> = offered.collect();
    let has =
        |(_, its): &&(&VisibleSource, Offered)| names.iter().all(|name| its.id_of(name).is_some());
    let with_all: Vec<_> = offered.iter().filter(has).collect();
    let quoted: Vec<_> = names.iter().map(|its| on_one_line(its)).collect();
    if let [(only, _)] = with_all[..] {
        return in_listed(view, only, names);
    }
    if !with_all.is_empty() {
        let places: Vec<_> = with_all.iter().map(|(its, _)| its.called()).collect();
        let is = if quoted.len() == 1 { "is" } else { "are" };
        return Ok(SkillsFound::Leads(Leads::Answers(format!(
            "{} {is} in several places: {}. Ask the person which one they mean, and call this \
             again with it as from.",
            joined(&quoted),
            listed_names(places)
        ))));
    }
    let is_somewhere = |name: &&&str| offered.iter().any(|(_, its)| its.id_of(name).is_some());
    let missing = names.iter().filter(|name| !is_somewhere(name));
    let missing: Vec<_> = missing.map(|its| on_one_line(its)).collect();
    if missing.is_empty() {
        return Err(refused(ONE_PLACE_AT_A_TIME));
    }
    let there = offered.iter().flat_map(|(_, its)| {
        let names = its.names(its.skills.keys().copied()).into_iter();
        names.map(|name| full_name(&its.called, &name))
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
        AddSkills::any_from(self.from.clone(), asked_in)
    }

    pub async fn asks(self, look: &Look, by: AskedBy) -> Result<Leads> {
        let Self {
            from,
            called,
            mark,
            repository,
            skills: versions,
            note,
            mut copies,
        } = self;
        let is_connector = matches!(from, SkillOrigin::Connector(_));
        let mut files = look.skill_files(by.thread)?;
        let mut skills = BTreeMap::new();
        for (id, is) in versions {
            let is_new = files.needs(&is.sum)?;
            let copy = match copies.remove(&id) {
                Some(copy) => copy,
                None => {
                    let its = (from.clone(), id.clone(), is.clone(), mark.clone());
                    let copy = look.copy_of_a_skill(|gateway| copy_to_request(gateway, its));
                    copy.await.map_err(|why| match is_connector {
                        true => refused(format!("{called}: {CONNECTOR_CANT_SEND}")),
                        false => why,
                    })?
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
        let asked_in = as_project(by.target)
            .project()
            .ok_or_else(|| refused(NOT_IN_A_PROJECT))?;
        let action = AddSkills::new((from, mark), repository, asked_in, skills);
        Ok(Leads::Asks(
            AnyAction::new(&action)
                .with_skills(files.written())
                .with_note(note),
        ))
    }
}

fn is_for_whole_group(settings: &Settings, by: AskedBy, from: &SkillOrigin) -> bool {
    let SkillOrigin::Connector(whose) = from else {
        return true;
    };
    let group = settings.group_of(by.target).and_then(Option::as_ref);
    let used_in = settings.used_in(*whose);
    used_in.is_none_or(|its| its.has_projects_in(group))
}

pub fn listed_for_agents(view: &View, by: AskedBy) -> Vec<Value> {
    let settings = &view.index().state;
    let mut all = vec![];
    for its in visible(view, by) {
        let is_known = view.mine::<State>().sources.contains_key(&its.from);
        if matches!(its.from, SkillOrigin::Connector(_)) && !is_known {
            continue;
        }
        let from = its.called();
        if let Some(why) = why_unreadable(view, &its) {
            all.push(json!({"from": from, "state": why}));
            continue;
        }
        let Some(offered) = Offered::of_listed(view, &its) else {
            continue;
        };
        for id in offered.skills.keys() {
            let state = match offered.is(id) {
                SkillIsNow::On => "on".to_owned(),
                SkillIsNow::Coming => "approved, but its files aren't there yet".to_owned(),
                SkillIsNow::CantBeUsed => format!("can't be used: {CAN_CHANGE}"),
                SkillIsNow::Off => "off".to_owned(),
            };
            let mut listed = json!({"name": offered.name(id), "from": from, "state": state});
            if offered.is(id) == SkillIsNow::On {
                let whole_group = is_for_whole_group(settings, by, &its.from);
                add_coverage(&mut listed, settings, by.target, whole_group, |project| {
                    project_uses_source(settings, project, &its.from)
                });
            }
            all.push(listed);
        }
        if offered.has_more {
            all.push(json!({"from": from, "state": LISTED_A_PART}));
        }
    }
    all
}
