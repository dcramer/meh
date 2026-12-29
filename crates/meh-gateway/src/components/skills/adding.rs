use super::{
    Sources, State,
    cache::{Place, Written},
    change_one,
    distribution::project_uses_source,
    from_github::unsaved,
    mark_now,
    model::{self, AtGitHub, Source},
    name, refused, settle,
};
use crate::{
    Result, Step, View,
    base::db::Stored,
    shared::{
        github::github_id,
        permissions::{self, AnyAction, Approval, GuardedAction, Look, Moot, Outcome, Prompt},
        repositories::{self, LastRead},
    },
};
use meh_daemon_common::{
    mcp_servers::skill_sources::label_servers,
    packs::{copy::Copy, frontmatter::shortened, listed::Version},
    private,
};
use meh_link::{
    api::{
        Scope,
        connector_skills::{FileToReview, HIDDEN_CHARACTERS, NotShown},
        github::GitHub,
        permissions::{PermissionState, Question, RequestedSkill, Source as From},
        settings::Change,
        skill_sources::SkillIsNow,
    },
    shared::{self, SignInUse, SkillOrigin},
    text_sanitize::on_one_line,
};
use meh_proto::{formatting, id::ProjectId, thread::ThreadTarget};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const PROJECT_IS_GONE: &str = "the project it was asked in is gone";
const IS_ANOTHER: &str = "another repository may have that name now";
const ANOTHER_ACCOUNT: &str = "it was read with another account than the one that's signed in now, so nobody knows if this \
     one may have it";
const ISNT_LISTED: &str = "that repository isn't in their skills any more";
const CONNECTOR_IS_GONE: &str = "that connector isn't used in this project any more";
const CONNECTOR_CHANGED: &str = "that connector, its sign-in or its key changed since";
const MAY_BE_ANOTHER: &str = "another repository may have that name now than the one in their extensions. If it's the right one, they can add it under Settings > Skills";
const CANT_TELL_YET: &str = "GitHub can't say right now if that's the repository in their extensions. Ask again later, an hour at most";
const HAS_NO_FILES: &str = "its files aren't there any more. Ask for it again";
const NO_ROOM: &str = "the gateway already keeps 1 GB of skills. Turn one off first";
const MOST_NAMED: usize = 5;
const SHORT_COMMIT: usize = 7;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddSkills {
    from: SkillOrigin,
    mark: String,
    asked_in: ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repository: Option<RequestedRepository>,
    skills: BTreeMap<String, RequestedVersion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedVersion {
    pub is: Version,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    not_shown: BTreeMap<String, NotShown>,
    #[serde(default)]
    scripts: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedRepository {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub is_private: bool,
    #[serde(default)]
    pub is_public: bool,
}

impl RequestedRepository {
    fn mark(&self, github: &GitHub) -> Option<String> {
        model::mark(self.id, self.is_private, github)
    }

    fn last_read(&self) -> LastRead {
        LastRead {
            id: self.id,
            name: self.name.clone(),
            commit: self.commit.clone(),
            needed_sign_in: self.is_private,
        }
    }

    fn is_same_as(&self, at: &AtGitHub) -> bool {
        let are_known = github_id(self.id).is_some() && github_id(at.id).is_some();
        self.id == at.id || (!are_known && self.commit == at.commit)
    }

    fn shown(&self) -> From {
        let Self { name, commit, .. } = self;
        let short = commit.get(..SHORT_COMMIT).unwrap_or(commit);
        From {
            repository: on_one_line(name),
            detail: format!("Commit {short}"),
            words: on_one_line(&format!("{name} at {short}")),
            url: format!("https://github.com/{name}/tree/{commit}"),
        }
    }
}

pub(super) fn requested(db: &Connection) -> Stored<Vec<AddSkills>> {
    let open = permissions::open(db)?.into_iter().filter(|its| {
        let may_go_on = [PermissionState::Waiting, PermissionState::Approved];
        its.action() == AddSkills::NAME && may_go_on.contains(&its.state())
    });
    let actions = open.filter_map(|its| serde_json::from_value(its.values().clone()).ok());
    Ok(actions.collect())
}

pub struct PreparedSkills {
    written: BTreeMap<String, Written>,
    is_another: bool,
}

struct Now<'a> {
    there: Where,
    states: BTreeMap<&'a str, SkillIsNow>,
    to_turn_on: BTreeMap<&'a str, &'a RequestedVersion>,
    is_another: bool,
}

struct Where {
    group: Option<String>,
    connector_is_used_in: Option<UsedIn>,
    is_listed: bool,
    is_used_there: bool,
    project: String,
}

struct UsedIn {
    targets: BTreeSet<ThreadTarget>,
    named: String,
}

pub fn group_of(group: Option<&String>) -> String {
    match group {
        Some(group) => format!("projects in {}", on_one_line(group)),
        None => "every project".to_owned(),
    }
}

pub(super) fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn summarized(names: &[String]) -> String {
    match names.len() {
        ..=MOST_NAMED => joined(names),
        many => format!("{many} skills"),
    }
}

pub(super) fn full_name(from: &str, name: &str) -> String {
    format!("{from}:{}", on_one_line(name))
}

fn called_in(settings: &shared::State, target: ThreadTarget, from: &SkillOrigin) -> String {
    let SkillOrigin::Connector(whose) = from else {
        return from.to_string();
    };
    let mut all = label_servers(settings, target, &BTreeSet::new()).into_iter();
    let its = all.find(|its| its.serving.whose() == Some(*whose));
    its.map_or_else(|| from.to_string(), |its| its.label)
}

fn projects_that_use(settings: &shared::State, from: &SkillOrigin) -> UsedIn {
    let projects = settings
        .projects
        .iter()
        .filter(|(id, _)| project_uses_source(settings, **id, from));
    let chats = settings
        .chats
        .keys()
        .filter(|id| project_uses_source(settings, **id, from));
    let targets: BTreeSet<ThreadTarget> = projects
        .clone()
        .map(|(id, _)| ThreadTarget::Project(*id))
        .chain(chats.clone().map(|id| ThreadTarget::Chat(*id)))
        .collect();
    let names = projects
        .map(|(_, its)| on_one_line(&its.name))
        .chain(chats.map(|_| "chats".to_owned()));
    let mut names: Vec<_> = names.collect();
    names.sort_by_key(|its| its.to_lowercase());
    let named = match names.len() {
        ..=MOST_NAMED => joined(&names),
        many => format!("{many} projects"),
    };
    UsedIn { targets, named }
}

fn they_are(names: &[String]) -> &'static str {
    match names {
        [_] => "it's",
        _ => "they're",
    }
}

pub(super) fn sentences(says: Vec<String>) -> String {
    let each = says.into_iter().enumerate();
    let each = each.map(|(at, says)| match at {
        0 => says,
        _ => formatting::capital(&says),
    });
    each.collect::<Vec<_>>().join(". ")
}

pub(super) fn would_replace(names: &str) -> String {
    format!(
        "they already have another skill called {names} from there, and it would be replaced. They \
         can choose under Settings > Skills"
    )
}

pub(super) fn says_theyre_on(names: &[String]) -> String {
    let they = they_are(names);
    format!(
        "{they} on: {}. Get what you need with skill_load",
        joined(names)
    )
}

pub(super) fn says_theyre_coming(names: &[String]) -> String {
    let they = they_are(names);
    format!(
        "{they} approved, but the files aren't there yet: {}",
        joined(names)
    )
}

impl RequestedVersion {
    pub fn of(is: Version, copy: &Copy) -> Self {
        let scripts = copy.files().values().filter(|its| its.is_executable());
        let scripts = scripts.count() as u64;
        let files = copy.files().iter();
        let not_shown = files.map(|(path, file)| {
            (
                path.clone(),
                meh_daemon_common::packs::not_shown_of(&file.content.0),
            )
        });
        Self {
            is,
            not_shown: not_shown.filter(|(_, its)| !its.is_empty()).collect(),
            scripts,
        }
    }

    fn contents(&self) -> String {
        let files = &self.is.files;
        let mut notes: BTreeMap<_, u64> = BTreeMap::new();
        for path in files.keys() {
            let file = FileToReview {
                path: path.clone(),
                not_shown: self.not_shown.get(path).copied().unwrap_or_default(),
                ..FileToReview::default()
            };
            for note in file.notes() {
                *notes.entry(note).or_default() += 1;
            }
        }
        if files.len() < 2 && notes.is_empty() && self.scripts == 0 {
            return String::new();
        }
        let mut says = vec![formatting::count(files.len() as u64, "file")];
        if self.scripts > 0 {
            says.push(formatting::count(self.scripts, "script"));
        }
        says.extend(notes.into_iter().map(|(note, count)| {
            let note = note.to_lowercase();
            match note == HIDDEN_CHARACTERS.to_lowercase() {
                true => note,
                false => format!("{count} {note}"),
            }
        }));
        says.join(", ")
    }
}

fn source_in<'a>(sources: &'a Sources, from: &SkillOrigin) -> Option<&'a Source> {
    sources.get(from).map(|its| &**its)
}

impl AddSkills {
    pub fn new(
        (from, mark): (SkillOrigin, String),
        repository: Option<RequestedRepository>,
        asked_in: ProjectId,
        skills: BTreeMap<String, RequestedVersion>,
    ) -> Self {
        Self {
            from,
            mark,
            asked_in,
            repository,
            skills,
        }
    }

    pub fn any_from(from: SkillOrigin, asked_in: ProjectId) -> AnyAction {
        let nothing = Self::new((from, String::new()), None, asked_in, BTreeMap::new());
        AnyAction::new(&nothing)
    }

    pub fn from(&self) -> &SkillOrigin {
        &self.from
    }

    pub fn version(&self, id: &str) -> Option<&Version> {
        self.skills.get(id).map(|its| &its.is)
    }

    fn where_its_used(&self, settings: &shared::State) -> std::result::Result<Where, Moot> {
        let target = settings.resolve_target(self.asked_in);
        let its_group = settings
            .group_of(target)
            .ok_or_else(|| Moot::Gone(PROJECT_IS_GONE.to_owned()))?;
        let target_name = settings.target_name(target).unwrap_or_default();
        let is_listed = settings.has_source(&self.from);
        let is_used = project_uses_source(settings, target, &self.from);
        let is_connector = matches!(self.from, SkillOrigin::Connector(_));
        if is_connector && !is_used {
            return Err(Moot::Gone(CONNECTOR_IS_GONE.to_owned()));
        }
        let listed = match &self.from {
            SkillOrigin::Repository(repository) => settings.skills.get(repository),
            SkillOrigin::Connector(_) => None,
        };
        let group = match listed {
            Some(listed) => listed.group.clone(),
            None => its_group.clone(),
        };
        Ok(Where {
            group,
            is_listed,
            is_used_there: !is_listed || is_used,
            connector_is_used_in: is_connector.then(|| projects_that_use(settings, &self.from)),
            project: on_one_line(&target_name),
        })
    }

    fn is_from_there(&self, view: &View, source: Option<&Source>) -> std::result::Result<(), Moot> {
        let github = &view.index().github;
        let is_its_account = |now: Option<String>, mark: &String| match now.as_ref() == Some(mark) {
            true => Ok(()),
            false => Err(Moot::Gone(ANOTHER_ACCOUNT.to_owned())),
        };
        let Some(repository) = &self.repository else {
            let now = mark_now(view, &self.from, source.unwrap_or(&Source::default()));
            return match now.as_ref() == Some(&self.mark) {
                true => Ok(()),
                false => Err(Moot::Gone(CONNECTOR_CHANGED.to_owned())),
            };
        };
        is_its_account(repository.mark(github), &self.mark)?;
        let settings = &view.index().state;
        let is_allowed = repository.is_public || settings.has_source(&self.from);
        if !is_allowed {
            return Err(Moot::Gone(ISNT_LISTED.to_owned()));
        }
        let Some((source, at)) = source.and_then(|its| Some((its, its.at.as_ref()?))) else {
            let (listed, now) = (self.from.to_string(), repository.last_read().into());
            let may_be_another = view.read(|db| repositories::may_be_another(db, &listed, &now));
            return match may_be_another {
                Ok(false) => Ok(()),
                Ok(true) if github_id(repository.id).is_none() => {
                    Err(Moot::Gone(CANT_TELL_YET.to_owned()))
                }
                _ => Err(Moot::Gone(MAY_BE_ANOTHER.to_owned())),
            };
        };
        if !repository.is_same_as(at) {
            return Err(Moot::Gone(IS_ANOTHER.to_owned()));
        }
        is_its_account(at.mark(github), &source.mark)
    }

    fn now(&self, view: &View) -> std::result::Result<Now<'_>, Moot> {
        let source = source_in(&view.mine::<State>().sources, &self.from);
        let there = self.where_its_used(&view.index().state)?;
        let is_from_there = self.is_from_there(view, source);
        if there.is_used_there {
            is_from_there.clone()?;
        }
        let is_another = is_from_there.is_err();
        Ok(Now {
            there,
            states: self.states(source),
            to_turn_on: match is_another {
                true => BTreeMap::new(),
                false => self.to_turn_on(source),
            },
            is_another,
        })
    }

    pub(super) fn asks_about(&self, github: &GitHub, source: &Source) -> BTreeSet<&str> {
        let is_from_there = match (&self.repository, &source.at) {
            (Some(repository), Some(at)) => {
                repository.is_same_as(at) && at.mark(github).as_ref() == Some(&source.mark)
            }
            (Some(_), None) => false,
            (None, _) => source.mark == self.mark,
        };
        match is_from_there {
            true => self.to_turn_on(Some(source)).into_keys().collect(),
            false => BTreeSet::new(),
        }
    }

    fn states(&self, source: Option<&Source>) -> BTreeMap<&str, SkillIsNow> {
        let ids = self.skills.keys();
        let each = ids.map(|id| {
            let is = source.map_or(SkillIsNow::Off, |its| its.is_now(id));
            (id.as_str(), is)
        });
        each.collect()
    }

    fn to_turn_on(&self, source: Option<&Source>) -> BTreeMap<&str, &RequestedVersion> {
        let states = self.states(source);
        let all = self.skills.iter().map(|(id, is)| (id.as_str(), is));
        all.filter(|(id, _)| !matches!(states[id], SkillIsNow::On | SkillIsNow::Coming))
            .collect()
    }

    fn name_in_use(&self, source: Option<&Source>) -> Option<String> {
        let source = source?;
        let mut all = self.to_turn_on(Some(source)).into_iter();
        let (_, taken) = all.find(|(id, its)| source.uses_name_for_another(id, &its.is.name))?;
        Some(on_one_line(&taken.is.name))
    }

    fn says(
        &self,
        (settings, source): (&shared::State, Option<&Source>),
        coming: &BTreeSet<&str>,
        is_used_there: bool,
    ) -> String {
        let from = called_in(settings, settings.resolve_target(self.asked_in), &self.from);
        let named = |is_coming: bool| {
            let its = self.skills.iter();
            let its = its.filter(|(id, _)| coming.contains(id.as_str()) == is_coming);
            let full = |(id, its): (&String, &RequestedVersion)| {
                let given = source.and_then(|source| source.given(id));
                let name = &given.unwrap_or(&its.is).name;
                match is_used_there && !is_coming {
                    true => full_name(&from, name),
                    false => on_one_line(name),
                }
            };
            let its: Vec<_> = its.map(full).collect();
            its
        };
        let (on, coming) = (named(false), named(true));
        let mut says = vec![];
        if !on.is_empty() {
            says.push(match is_used_there {
                true => says_theyre_on(&on),
                false => {
                    let them = if on.len() == 1 { "it" } else { "them" };
                    format!(
                        "{} on, but not used in this project, so you can't load {them} here: {}",
                        they_are(&on),
                        joined(&on)
                    )
                }
            });
        }
        if !coming.is_empty() {
            says.push(says_theyre_coming(&coming));
        }
        sentences(says)
    }

    fn names<'a>(all: impl IntoIterator<Item = &'a RequestedVersion>) -> Vec<String> {
        let names = all.into_iter().map(|its| on_one_line(&its.is.name));
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }

    fn only_says_its_there(&self, now: &Now, from: &str) -> Question {
        let (project, group) = (&now.there.project, group_of(now.there.group.as_ref()));
        let names = Self::names(self.skills.values());
        let (is, them) = match &*names {
            [_] => ("is", "it"),
            _ => ("are", "them"),
        };
        let names = joined(&names);
        let text = match now.is_another {
            true => format!(
                "You have a repository called {from} already, for {group}, but this may be \
                 another one. {project}, where this was asked, doesn't use it."
            ),
            false => format!(
                "You have {from} already, for {group}, and {names} {is} turned on there. \
                 {project}, where this was asked, doesn't get {them}."
            ),
        };
        Question {
            title: format!("Say that you have {from}?"),
            text: format!("{text} Nothing changes: the agent only learns that you have it."),
            button: "Say it".to_owned(),
            source: self.repository.as_ref().map(RequestedRepository::shown),
            ..Question::default()
        }
    }

    fn text(names: &[String], now: &Now, (from, is_trusted): (&str, bool)) -> String {
        let there = &now.there;
        let is_one = names.len() == 1;
        let group = group_of(there.group.as_ref());
        let first = match (&there.is_used_there, is_one) {
            (true, _) if let Some(used_in) = &there.connector_is_used_in => {
                let them = if is_one { "it" } else { "them" };
                format!(
                    "Agents can use {them} where {from} is used: {}.",
                    used_in.named
                )
            }
            (true, true) => format!("Agents can use it in {group}."),
            (true, false) => format!("Agents can use them in {group}."),
            (false, _) => {
                let project = &there.project;
                let (they, them) = if is_one {
                    ("It's", "it")
                } else {
                    ("They're", "them")
                };
                format!(
                    "You have {from} already, for {group}. {they} turned on there, and {project}, \
                     where this was asked, doesn't get {them}."
                )
            }
        };
        let versions = match is_trusted {
            true => format!("New versions from {from} go live without a review."),
            false => "New versions wait for your review.".to_owned(),
        };
        let on = now.states.len() - now.to_turn_on.len();
        let others = (on > 0).then(|| match on {
            1 => " The other one it asked for is on there already.".to_owned(),
            _ => format!(" The other {on} it asked for are on there already."),
        });
        format!("{first}{} {versions}", others.unwrap_or_default())
    }

    fn lists_its_repository(&self, step: &mut Step) -> Result<()> {
        let SkillOrigin::Repository(repository) = &self.from else {
            return Ok(());
        };
        let settings = step.settings();
        if settings.skills.contains_key(repository) {
            return Ok(());
        }
        let sign_in = match settings.extension_repositories.contains_key(repository) {
            true => settings.sign_in_use(repository),
            false => SignInUse::Never,
        };
        let target = settings.resolve_target(self.asked_in);
        let group = settings
            .group_of(target)
            .ok_or_else(|| refused(PROJECT_IS_GONE))?
            .clone();
        step.set(&Change::AddSkills {
            repository: repository.clone(),
            group,
        })?;
        step.edit(|state| {
            let its = state.skills.get_mut(repository);
            its.into_iter().for_each(|its| its.sign_in = sign_in);
            Ok(())
        })?;
        let known = self.repository.as_ref().map(RequestedRepository::last_read);
        known.map_or(Ok(()), |its| {
            repositories::keep_access(step, repository, &its.into())
        })
    }

    fn puts_in_use(&self, source: &mut Source, ids: &BTreeSet<String>) {
        if source.at.is_none() || self.repository.is_none() {
            if let Some(its) = &self.repository {
                source.leads_to(its.id.to_string());
                source.at = Some(AtGitHub {
                    id: its.id,
                    name: its.name.clone(),
                    is_private: its.is_private,
                    ..AtGitHub::default()
                });
            }
            source.is_now_from(self.mark.clone());
        }
        for (id, is) in self.skills.iter().filter(|(id, _)| ids.contains(*id)) {
            source.puts_in_use(id, &is.is);
        }
        source.settles();
    }
}

impl GuardedAction for AddSkills {
    const NAME: &'static str = "skills_add";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = PreparedSkills;

    fn subject(&self) -> String {
        self.from.to_string()
    }

    fn is_same(&self, other: &Self) -> bool {
        let mut other = other.clone();
        if let (Some(one), Some(its)) = (&self.repository, &mut other.repository) {
            let are_known = github_id(one.id).is_some() && github_id(its.id).is_some();
            if !are_known && !one.is_private && !its.is_private {
                its.id = one.id;
                other.mark.clone_from(&self.mark);
            }
        }
        *self == other
    }

    fn is_answered(&self, step: &mut Step, shown: &BTreeSet<String>) -> Result<()> {
        step.edit(|state| {
            for id in shown {
                state.has_answered_for_skill(&self.from, id);
            }
            Ok(())
        })
    }

    fn narrow(&self, leaves_out: &BTreeSet<String>) -> Option<Self> {
        let mut its = self.clone();
        its.skills.retain(|id, _| !leaves_out.contains(id));
        Some(its)
    }

    fn prompt(&self, view: &View) -> std::result::Result<Prompt, Moot> {
        let settings = &view.index().state;
        let source = source_in(&view.mine::<State>().sources, &self.from);
        let now = self.now(view)?;
        let Now {
            there,
            states,
            to_turn_on,
            ..
        } = &now;
        if there.is_used_there && to_turn_on.is_empty() {
            let coming = states.iter().filter(|(_, is)| **is == SkillIsNow::Coming);
            let coming = coming.map(|(id, _)| *id).collect();
            return Err(Moot::Done(Outcome {
                says: self.says((settings, source), &coming, true),
                renews_agent: false,
                awaits: None,
            }));
        }
        if let Some(taken) = self.name_in_use(source).filter(|_| there.is_used_there) {
            return Err(Moot::Gone(would_replace(&taken)));
        }
        let none = Source::default();
        let its_name = || name(settings, &self.from, source.unwrap_or(&none));
        let from = there.is_used_there.then(its_name).flatten();
        let from = from.or_else(|| Some(self.repository.as_ref()?.name.clone()));
        let from = on_one_line(&from.unwrap_or_else(|| self.from.to_string()));
        let mut skills: Vec<_> = to_turn_on
            .iter()
            .map(|(id, its @ RequestedVersion { is, .. })| RequestedSkill {
                id: (*id).to_owned(),
                name: on_one_line(&is.name),
                about: shortened(&on_one_line(&is.about)),
                sum: is.sum.clone(),
                contents: its.contents(),
            })
            .collect();
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<_> = skills.iter().map(|its| its.name.clone()).collect();
        let what = summarized(&names);
        let asked = match there.is_used_there {
            true => what.clone(),
            false => summarized(&Self::names(self.skills.values())),
        };
        let is_trusted = source.is_some_and(|its| its.is_trusted);
        let mut its_source = self.repository.as_ref().map(RequestedRepository::shown);
        if let Some(shown) = its_source.as_mut().filter(|_| !there.is_listed) {
            let whose = group_of(there.group.as_ref());
            shown.detail = format!(
                "{}. Also adds {from} to your skills, for {whose}, with its others off.",
                shown.detail
            );
        }
        let question = match names.is_empty() {
            true => self.only_says_its_there(&now, &from),
            false => Question {
                title: match &*names {
                    [one] => format!("Turn on {one} from {from}?"),
                    _ => format!("Turn on skills from {from}?"),
                },
                text: Self::text(&names, &now, (&from, is_trusted)),
                button: "Turn on".to_owned(),
                source: its_source,
                skills,
                ..Question::default()
            },
        };
        let (doing, done) = match names.is_empty() {
            true => (
                format!("Saying that you have {from}"),
                format!("You said that you have {from}"),
            ),
            false => (
                format!("Turning on {what}"),
                format!("You turned on {what} from {from}"),
            ),
        };
        Ok(Prompt {
            title: format!("Turn on {asked} from {from}"),
            doing,
            done,
            declined: format!("You didn't turn on {asked} from {from}"),
            question,
            basis: json!([
                there.is_listed,
                there.group,
                there.is_used_there,
                there.connector_is_used_in.as_ref().map(|its| &its.targets),
                is_trusted,
                states,
                now.is_another
            ])
            .to_string(),
        })
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Self::Prepared> {
        let action = approval.action();
        let (root, now) = look.as_approved(approval, |view| {
            let root = view.mine::<State>().copies.root().to_owned();
            (root, action.now(view))
        })?;
        let Now {
            to_turn_on,
            is_another,
            ..
        } = now.map_err(|moot| {
            let (Moot::Done(Outcome { says: why, .. }) | Moot::Gone(why)) = moot;
            refused(why)
        })?;
        let to_turn_on = to_turn_on.into_iter();
        let to_turn_on = to_turn_on.map(|(id, its)| (id.to_owned(), its.is.sum.clone()));
        let to_turn_on: Vec<_> = to_turn_on.collect();
        let mut all = BTreeMap::new();
        for (id, sum) in to_turn_on {
            let kept = look.skill_of_a_request(approval, &sum)?;
            let kept = kept.ok_or_else(|| refused(HAS_NO_FILES))?;
            let (root, place) = (root.clone(), Place::approved(&action.from, &sum));
            let writing = meh_telemetry::blocking(move || {
                let written = place.write(&root, &Copy::read(&kept, &sum)?)?;
                written.reaches_disk()?;
                Ok(written)
            });
            let written = writing.await.map_err(|error| unsaved(error.into()))?;
            all.insert(id, written.map_err(unsaved)?);
        }
        Ok(PreparedSkills {
            written: all,
            is_another,
        })
    }

    fn apply(step: &mut Step, approval: Approval<Self>, ready: Self::Prepared) -> Result<Outcome> {
        let PreparedSkills {
            written: ready,
            is_another,
        } = ready;
        let action = approval.into_action();
        if is_another {
            return Ok(Outcome {
                says: format!(
                    "they have a repository called {} already, but it's not used in this project",
                    action.from
                ),
                renews_agent: false,
                awaits: None,
            });
        }
        let state = step.mine::<State>();
        if !state.copies.has_room_for(ready.values()) {
            return Err(refused(NO_ROOM));
        }
        let source = source_in(&state.sources, &action.from);
        let coming = action.states(source).into_iter();
        let coming = coming.filter(|(_, is)| *is == SkillIsNow::Coming);
        let coming: BTreeSet<_> = coming.map(|(id, _)| id).collect();
        let there = action.where_its_used(step.settings());
        let is_used_there = there.is_ok_and(|its| its.is_used_there);
        if ready.is_empty() {
            return Ok(Outcome {
                says: action.says((step.settings(), source), &coming, is_used_there),
                renews_agent: false,
                awaits: None,
            });
        }
        action.lists_its_repository(step)?;
        let ids: BTreeSet<_> = ready.keys().cloned().collect();
        let mut kept = vec![];
        for written in ready.into_values() {
            kept.push(written.stays().map_err(unsaved)?);
        }
        if let Some(first) = kept.first() {
            let file = first.place().file(step.mine::<State>().copies.root());
            private::bring_folder_to_disk(&file).map_err(unsaved)?;
        }
        step.change(move |state: &mut State| {
            kept.into_iter().for_each(|its| state.copies.has_kept(its));
        });
        settle(step, |all| {
            change_one(all, &action.from, |source| action.puts_in_use(source, &ids));
        })?;
        let source = step.mine::<State>().sources.get(&action.from).cloned();
        let source = source.unwrap_or_default();
        let of = name(step.settings(), &action.from, &source);
        let of = of.unwrap_or_else(|| action.from.to_string());
        for id in &ids {
            let name = on_one_line(&action.skills[id].is.name);
            step.log(format!("approved {name} from {of}"));
        }
        step.is_followed_anyway();
        Ok(Outcome {
            says: action.says((step.settings(), Some(&source)), &coming, is_used_there),
            renews_agent: false,
            awaits: None,
        })
    }
}
