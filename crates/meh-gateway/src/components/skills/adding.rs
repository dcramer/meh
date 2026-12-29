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
    shared::permissions::{Approval, GuardedAction, Look, Moot, Outcome, Prompt},
};
use meh_daemon_common::{
    packs::{copy::Copy, frontmatter::shortened, listed::Version},
    private,
};
use meh_link::{
    api::{
        Scope,
        connector_skills::{FileToReview, HIDDEN_CHARACTERS, NotShown},
        github::GitHub,
        permissions::{Question, RequestedSkill, Source as From},
        settings::Change,
        skill_sources::SkillIsNow,
    },
    shared::{self, SignInUse, SkillOrigin},
    text_sanitize::on_one_line,
};
use meh_proto::{formatting, id::ProjectId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const PROJECT_IS_GONE: &str = "the project it was asked in is gone";
const IS_ANOTHER: &str = "another repository may have that name now";
const ANOTHER_ACCOUNT: &str = "it was read with another account than the one that's signed in now, so nobody knows if this \
     one may have it";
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedRepository {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub is_private: bool,
}

impl RequestedRepository {
    fn mark(&self, github: &GitHub) -> Option<String> {
        model::mark(self.id, self.is_private, github)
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

pub struct PreparedSkills(BTreeMap<String, Written>);

struct Where {
    group: Option<String>,
    is_listed: bool,
    is_used_there: bool,
    project: String,
}

fn group_of(group: Option<&String>) -> String {
    match group {
        Some(group) => format!("projects in {}", on_one_line(group)),
        None => "every project".to_owned(),
    }
}

fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

impl RequestedVersion {
    #[cfg(test)]
    pub fn of(is: Version, copy: &Copy) -> Self {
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
        if files.len() < 2 && notes.is_empty() {
            return String::new();
        }
        let mut says = vec![formatting::count(files.len() as u64, "file")];
        let scripts = files.values().filter(|its| its.is_program).count() as u64;
        if scripts > 0 {
            says.push(formatting::count(scripts, "script"));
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
    #[cfg(test)]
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

    pub fn from(&self) -> &SkillOrigin {
        &self.from
    }

    pub fn version(&self, id: &str) -> Option<&Version> {
        self.skills.get(id).map(|its| &its.is)
    }

    fn where_its_used(&self, settings: &shared::State) -> std::result::Result<Where, Moot> {
        let project = settings.projects.get(&self.asked_in);
        let project = project.ok_or_else(|| Moot::Gone(PROJECT_IS_GONE.to_owned()))?;
        let is_listed = settings.has_source(&self.from);
        let listed = match &self.from {
            SkillOrigin::Repository(repository) => settings.skills.get(repository),
            SkillOrigin::Connector(_) => None,
        };
        let group = match listed {
            Some(listed) => listed.group.clone(),
            None => project.group.clone(),
        };
        Ok(Where {
            group,
            is_listed,
            is_used_there: !is_listed || project_uses_source(settings, self.asked_in, &self.from),
            project: on_one_line(&project.name),
        })
    }

    fn is_from_there(&self, view: &View, source: Option<&Source>) -> std::result::Result<(), Moot> {
        let at = source.and_then(|its| its.at.as_ref());
        let its_id = self.repository.as_ref().map(|its| its.id);
        if at.is_some_and(|at| Some(at.id) != its_id) {
            return Err(Moot::Gone(IS_ANOTHER.to_owned()));
        }
        let now = match (&self.repository, at) {
            (Some(repository), None) => repository.mark(&view.index().github),
            _ => mark_now(view, &self.from, source.unwrap_or(&Source::default())),
        };
        match now.as_ref() == Some(&self.mark) {
            true => Ok(()),
            false => Err(Moot::Gone(ANOTHER_ACCOUNT.to_owned())),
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

    fn says(&self, coming: &BTreeSet<&str>, is_used_there: bool) -> String {
        let named = |is_coming: bool| {
            let its = self.skills.iter();
            let its = its.filter(|(id, _)| coming.contains(id.as_str()) == is_coming);
            let full = |RequestedVersion { is, .. }: &RequestedVersion| match is_used_there
                && !is_coming
            {
                true => format!("{}:{}", self.from, on_one_line(&is.name)),
                false => on_one_line(&is.name),
            };
            let its: Vec<_> = its.map(|(_, is)| full(is)).collect();
            its
        };
        let (on, coming) = (named(false), named(true));
        let they = |names: &[String]| if names.len() == 1 { "it's" } else { "they're" };
        let mut says = vec![];
        if !on.is_empty() {
            let (names, they) = (joined(&on), they(&on));
            says.push(match is_used_there {
                true => format!("{they} on: {names}. Get what you need with skill_load"),
                false => {
                    let them = if on.len() == 1 { "it" } else { "them" };
                    format!(
                        "{they} on, but not used in this project, so you can't load {them} here: \
                         {names}"
                    )
                }
            });
        }
        if !coming.is_empty() {
            let (names, they) = (joined(&coming), they(&coming));
            says.push(format!(
                "{they} approved, but the files aren't there yet: {names}"
            ));
        }
        says.join(". ")
    }

    fn text(&self, count: usize, there: &Where, (from, is_trusted): (&str, bool)) -> String {
        let is_one = count == 1;
        let group = group_of(there.group.as_ref());
        let first = match (&there.is_used_there, is_one) {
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
        format!("{first} {versions}")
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
        let project = settings.projects.get(&self.asked_in);
        let group = project
            .ok_or_else(|| refused(PROJECT_IS_GONE))?
            .group
            .clone();
        step.set(&Change::AddSkills {
            repository: repository.clone(),
            group,
        })?;
        step.edit(|state| {
            let its = state.skills.get_mut(repository);
            its.into_iter().for_each(|its| its.sign_in = sign_in);
            Ok(())
        })
    }

    fn puts_in_use(&self, source: &mut Source, ids: &BTreeSet<String>) {
        if let (None, Some(its)) = (&source.at, &self.repository) {
            source.leads_to(its.id.to_string());
            source.at = Some(AtGitHub {
                id: its.id,
                name: its.name.clone(),
                is_private: its.is_private,
                ..AtGitHub::default()
            });
        }
        source.is_now_from(self.mark.clone());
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

    fn narrow(&self, leaves_out: &BTreeSet<String>) -> Option<Self> {
        let mut its = self.clone();
        its.skills.retain(|id, _| !leaves_out.contains(id));
        Some(its)
    }

    fn prompt(&self, view: &View) -> std::result::Result<Prompt, Moot> {
        let settings = &view.index().state;
        let source = source_in(&view.mine::<State>().sources, &self.from);
        let there = self.where_its_used(settings)?;
        self.is_from_there(view, source)?;
        let states = self.states(source);
        let to_turn_on = self.to_turn_on(source);
        if to_turn_on.is_empty() {
            let coming = states.iter().filter(|(_, is)| **is == SkillIsNow::Coming);
            let coming = coming.map(|(id, _)| *id).collect();
            return Err(Moot::Done(Outcome {
                says: self.says(&coming, there.is_used_there),
                renews_agent: false,
                awaits: None,
            }));
        }
        let from = source.and_then(|its| name(settings, &self.from, its));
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
        let what = match names.len() {
            ..=MOST_NAMED => joined(&names),
            many => format!("{many} skills"),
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
        Ok(Prompt {
            title: format!("Turn on {what} from {from}"),
            doing: format!("Turning on {what}"),
            done: format!("You turned on {what} from {from}"),
            declined: format!("You didn't turn on {what} from {from}"),
            question: Question {
                title: match &*names {
                    [one] => format!("Turn on {one} from {from}?"),
                    _ => format!("Turn on skills from {from}?"),
                },
                text: self.text(names.len(), &there, (&from, is_trusted)),
                button: "Turn on".to_owned(),
                source: its_source,
                skills,
                ..Question::default()
            },
            basis: json!([
                there.is_listed,
                there.group,
                there.is_used_there,
                is_trusted,
                states
            ])
            .to_string(),
        })
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Self::Prepared> {
        let action = approval.action();
        let (root, to_turn_on) = look.view(|view| {
            let state = view.mine::<State>();
            let its = action.to_turn_on(source_in(&state.sources, &action.from));
            let its = its
                .into_iter()
                .map(|(id, its)| (id.to_owned(), its.is.sum.clone()));
            (state.copies.root().to_owned(), its.collect::<Vec<_>>())
        });
        let mut ready = BTreeMap::new();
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
            ready.insert(id, written.map_err(unsaved)?);
        }
        Ok(PreparedSkills(ready))
    }

    fn apply(step: &mut Step, approval: Approval<Self>, ready: Self::Prepared) -> Result<Outcome> {
        let PreparedSkills(ready) = ready;
        let action = approval.into_action();
        let state = step.mine::<State>();
        if !state.copies.has_room_for(ready.values()) {
            return Err(refused(NO_ROOM));
        }
        let source = source_in(&state.sources, &action.from);
        let coming = action.states(source).into_iter();
        let coming = coming.filter(|(_, is)| *is == SkillIsNow::Coming);
        let coming: BTreeSet<_> = coming.map(|(id, _)| id).collect();
        action.lists_its_repository(step)?;
        let ids: BTreeSet<_> = ready.keys().cloned().collect();
        let mut kept = vec![];
        for written in ready.into_values() {
            kept.push(written.stays().map_err(unsaved)?);
        }
        if let Some((place, _)) = kept.first() {
            let file = place.file(step.mine::<State>().copies.root());
            private::bring_folder_to_disk(&file).map_err(unsaved)?;
        }
        step.change(move |state: &mut State| {
            kept.into_iter().for_each(|its| state.copies.has_kept(its));
        });
        settle(step, |all| {
            change_one(all, &action.from, |source| action.puts_in_use(source, &ids));
        })?;
        for id in &ids {
            let name = on_one_line(&action.skills[id].is.name);
            step.log(format!("approved {name} from {}", action.from));
        }
        step.edit(|state| {
            for id in action.skills.keys() {
                state.has_answered_for_skill(&action.from, id);
            }
            Ok(())
        })?;
        step.is_followed_anyway();
        let there = action.where_its_used(step.settings());
        let is_used_there = there.is_ok_and(|its| its.is_used_there);
        Ok(Outcome {
            says: action.says(&coming, is_used_there),
            renews_agent: false,
            awaits: None,
        })
    }
}
