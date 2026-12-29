mod bullets;
pub mod space;

pub use bullets::{Edit, ListMarker, MarkerKind, after_newline, list_markers, newline};

use crate::{
    formatting::{self, sentence},
    link_to,
    outbox::{To, Unsent},
    provider_keys,
};
use meh_link::{
    api::{
        Index, Listed, Whose, WorkerInfo,
        agents::{self, Presence},
        profiles::Room,
    },
    habitat::{HabitatKind, Wanted},
    placement, recent_defaults,
    shared::{PromptSource, State, Where},
};
use meh_proto::{
    event::ModelChoice,
    id::{ChatId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
    thread::{Needs, ThreadTarget},
};
use std::collections::{BTreeMap, BTreeSet};

pub const NEW: &str = "new";

pub fn continues(thread: ThreadId, title: &str) -> String {
    format!("Continue “{title}”: {}", link_to(thread))
}

pub fn above(words: &str, typed: &str) -> String {
    match (words.trim().is_empty(), typed.trim().is_empty()) {
        (_, true) => words.to_owned(),
        (true, false) => typed.to_owned(),
        (false, false) => format!("{words}\n\n{typed}"),
    }
}

pub fn catches_up(draft: &str, shown: &str, typed: &str) -> String {
    match draft.strip_suffix(shown) {
        Some(before) => above(before.trim_end(), typed),
        None => typed.to_owned(),
    }
}

pub fn below(typed: &str, words: &str) -> String {
    match typed.trim_end() {
        "" => words.to_owned(),
        typed => format!("{typed}\n\n{words}"),
    }
}

pub fn without(words: &str, typed: &str) -> String {
    let rest = typed.trim_start().strip_prefix(words.trim());
    let rest = rest.filter(|rest| !rest.starts_with(char::is_alphanumeric));
    rest.map_or(typed, str::trim_start).to_owned()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub on: Option<Where>,
    pub profile: Option<ProfileId>,
    pub model: Option<ModelChoice>,
    pub picked: Picked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub on: bool,
    pub profile: bool,
}

impl Start {
    pub fn usual(index: &Index, target: impl Into<ThreadTarget>, last: Option<&Where>) -> Self {
        let target = target.into();
        let could_run = |on: &Where| {
            let may = placement::may(index, target, on).unwrap_or_default();
            let mut online = may.into_iter().filter(|id| index.device(*id).is_there());
            online.any(|id| placement::can_start(index, id, target).is_ok())
        };
        let recent = recent_defaults::device(index, target).map(|id| Where::Computer { id });
        let mut used = last.cloned().into_iter().chain(recent);
        let on = used.find(could_run).or_else(|| {
            let places = computers(index, target, last);
            let may = |place: &&Computer| {
                place.is_there && placement::runs(index, place.worker, target).is_ok()
            };
            let place = places.iter().filter(may).find(|place| place.has_checkout);
            let place = place.or_else(|| places.iter().find(may)).or(places.first());
            place.map(|place| Where::Computer { id: place.worker })
        });
        let profile = usual_profile(index, target, on.as_ref());
        Self {
            on,
            profile,
            ..Self::default()
        }
    }

    pub fn after(index: &Index, thread: ThreadId) -> Option<(ThreadTarget, Self)> {
        let listed = index.threads.get(&thread)?;
        let target = Some(listed.target).filter(|its| its.space().is_none())?;
        let its = Self {
            on: Some(Where::Computer { id: listed.worker }),
            profile: Some(listed.summary.profile),
            model: Some(listed.summary.choice.clone()),
            picked: Picked {
                on: true,
                profile: true,
            },
        };
        Some((target, its.for_project(index, target, None)))
    }

    pub fn again(unsent: &Unsent) -> Option<Self> {
        let To::NewThread(start) = &unsent.to else {
            return None;
        };
        Some(Self {
            on: Some(start.on.clone()),
            profile: Some(start.profile),
            model: Some(start.choice.clone()),
            picked: Picked {
                on: true,
                profile: true,
            },
        })
    }

    pub fn pick_place(&mut self, on: Where) {
        self.on = Some(on);
        self.picked.on = true;
    }

    pub(crate) fn with(profile: Option<ProfileId>, model: Option<ModelChoice>) -> Self {
        Self {
            profile,
            model,
            picked: Picked {
                profile: profile.is_some(),
                ..Picked::default()
            },
            ..Self::default()
        }
    }

    pub fn pick_profile(&mut self, profile: ProfileId) {
        if self.profile != Some(profile) {
            self.model = None;
        }
        self.profile = Some(profile);
        self.picked.profile = true;
    }

    pub fn pick_model(&mut self, choice: ModelChoice) {
        self.model = Some(choice);
        self.picked.profile = self.profile.is_some();
    }

    pub fn offered(&self, index: &Index, target: impl Into<ThreadTarget>) -> Vec<agents::Offered> {
        let target = target.into();
        let on = self.on.as_ref().unwrap_or(&Where::Anywhere);
        let of = |profile| agents::offered(index, target, profile, on);
        self.profile.map_or(vec![], of)
    }

    pub fn choice(&self, index: &Index, target: impl Into<ThreadTarget>) -> Option<ModelChoice> {
        let target = target.into();
        let profile = self.profile?;
        let on = self.on.as_ref().unwrap_or(&Where::Anywhere);
        let usual = || agents::usual(index, target, profile, on);
        Some(self.model.clone().unwrap_or_else(usual))
    }

    pub fn for_project(
        &self,
        index: &Index,
        target: impl Into<ThreadTarget>,
        last: Option<&Where>,
    ) -> Self {
        let target = target.into();
        let mut start = Self::usual(index, target, last);
        let profile = self.profile.filter(|_| self.picked.profile);
        if let Some(profile) = profile.filter(|id| placement::suits(&index.state, target, *id)) {
            start.pick_profile(profile);
        }
        if let Some(on) = self.on.clone().filter(|_| self.picked.on) {
            let may = placement::may(index, target, &on).unwrap_or_default();
            let mut may = may.into_iter();
            if may.any(|id| placement::can_start(index, id, target).is_ok()) {
                start.pick_place(on);
            }
        }
        if start.profile == self.profile {
            start.model.clone_from(&self.model);
        }
        start
    }

    pub fn complete(
        &mut self,
        index: &Index,
        target: impl Into<ThreadTarget>,
        last: Option<&Where>,
    ) -> bool {
        let target = target.into();
        let guessed_wrong = self.guessed_before_its_folder_was_known(index, target);
        let before = self.clone();
        let needs_a_model = |id| placement::needs_a_model(index, id).is_some();
        if self.on.is_none() || self.profile.is_none() || guessed_wrong {
            let usual = Self::usual(index, target, last);
            if self.on.is_none() || guessed_wrong {
                self.on = usual.on.or(self.on.take());
            }
            if self.profile.is_none() || (guessed_wrong && !self.picked.profile) {
                self.profile = usual.profile.or(self.profile);
            }
        }
        if !self.picked.profile && self.profile.is_some_and(needs_a_model) {
            self.profile = usual_profile(index, target, self.on.as_ref()).or(self.profile);
        }
        if self.profile != before.profile {
            self.model = None;
        }
        *self != before
    }

    fn guessed_before_its_folder_was_known(&self, index: &Index, target: ThreadTarget) -> bool {
        let Some(Where::Computer { id: on }) = self.on.as_ref().filter(|_| !self.picked.on) else {
            return false;
        };
        let has_it = |info: &WorkerInfo| placement::has_checkout(info, target);
        !index.workers.get(on).is_some_and(has_it)
            && index
                .workers
                .iter()
                .any(|(id, info)| index.device(*id).is_online() && has_it(info))
    }

    pub fn whose_skills(&self, target: impl Into<ThreadTarget>) -> Option<Whose> {
        let target = target.into();
        Some(Whose::New {
            target,
            profile: self.profile?,
            on: self.on.clone()?,
        })
    }

    pub fn worker(&self, index: &Index, target: impl Into<ThreadTarget>) -> Option<DeviceId> {
        let target = target.into();
        let on = self.on.as_ref()?;
        if let Where::Computer { id } = on {
            return Some(*id);
        }
        let choice = self.choice(index, target);
        let picked = self.profile.zip(choice).and_then(|(profile, choice)| {
            let model = Some(&*choice.model);
            placement::pick_or_wait_for_a_sign_in(index, target, profile, model, on).ok()
        });
        picked.or_else(|| placement::sign_in_at(index, target, on))
    }
}

fn usual_profile(index: &Index, target: ThreadTarget, on: Option<&Where>) -> Option<ProfileId> {
    let mut allowed = placement::allowed(&index.state, target);
    allowed.retain(|id| placement::suits(&index.state, target, *id));
    let ready = |id: &ProfileId| {
        let on = on.unwrap_or(&Where::Anywhere);
        placement::pick(index, target, *id, None, on).is_ok()
    };
    let has_a_model = |id: &ProfileId| placement::needs_a_model(index, *id).is_none();
    let last = recent_defaults::profile(index, target);
    last.filter(has_a_model)
        .or_else(|| allowed.iter().copied().find(ready))
        .or_else(|| allowed.iter().copied().find(has_a_model))
        .or(last)
        .or(allowed.first().copied())
}

pub fn targets(state: &State) -> impl Iterator<Item = ThreadTarget> {
    let has_profile = |id: &ChatId| {
        state
            .profiles_on()
            .any(|(profile, _)| state.chat_of(*profile) == Some(*id))
    };
    let projects = state.projects.keys().copied().map(ThreadTarget::Project);
    let with_profile = state
        .chats
        .keys()
        .copied()
        .filter(move |id| has_profile(id))
        .map(ThreadTarget::Chat);
    let without_profile = state
        .chats
        .keys()
        .copied()
        .filter(move |id| !has_profile(id))
        .map(ThreadTarget::Chat);
    projects.chain(with_profile).chain(without_profile)
}

pub fn likely_target(
    targets: impl IntoIterator<Item = ThreadTarget>,
    last_used: Option<ThreadTarget>,
) -> Option<ThreadTarget> {
    let targets: Vec<_> = targets.into_iter().collect();
    if let Some(last) = last_used.filter(|last| targets.contains(last)) {
        return Some(last);
    }
    let projects = targets.iter().copied().filter(|its| !its.is_chat());
    let projects: Vec<_> = projects.collect();
    match projects[..] {
        [] => targets.first().copied(),
        [only] => Some(only),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Full,
    IconForPlace,
    LogoForProfile,
    ModelAlone,
    One,
}

impl Fit {
    pub fn into(room: f32, width: impl Fn(Self) -> f32) -> Self {
        [
            Self::Full,
            Self::IconForPlace,
            Self::LogoForProfile,
            Self::ModelAlone,
        ]
        .into_iter()
        .find(|fit| width(*fit) <= room)
        .unwrap_or(Self::One)
    }
}

pub fn where_name(index: &Index, on: &Where) -> String {
    match on {
        Where::Anywhere => "Anywhere".to_owned(),
        Where::Tag { tag } => index.tag(tag).name,
        Where::Computer { id } => name(index, *id),
    }
}

pub fn name(index: &Index, id: DeviceId) -> String {
    index
        .state
        .devices
        .get(&id)
        .map_or_else(|| "A device".to_owned(), |device| device.name.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Computer {
    pub worker: DeviceId,
    pub name: String,
    pub is_there: bool,
    pub has_checkout: bool,
    pub last_used: bool,
}

pub fn computers(
    index: &Index,
    target: impl Into<ThreadTarget>,
    last: Option<&Where>,
) -> Vec<Computer> {
    let target = target.into();
    let mut computers: Vec<_> = index
        .workers
        .iter()
        .filter_map(|(&worker, info)| {
            Some(Computer {
                worker,
                name: index.state.devices.get(&worker)?.name.clone(),
                is_there: index.device(worker).is_there(),
                has_checkout: placement::has_checkout(info, target),
                last_used: last == Some(&Where::Computer { id: worker }),
            })
        })
        .collect();
    computers.sort_by_key(|c| (!c.last_used, !c.has_checkout, !c.is_there, c.name.clone()));
    computers
}

pub fn prompt_target(
    index: &Index,
    project: Option<ProjectId>,
    thread: Option<ThreadId>,
    source: Option<&PromptSource>,
) -> Option<ThreadTarget> {
    let state = &index.state;
    let named = project.map(|project| state.resolve_target(project));
    let named = named.filter(|target| state.has_target(*target));
    let of_the_thread = || {
        let target = index.threads.get(&thread?)?.target;
        Some(target).filter(|target| target.space().is_none())
    };
    let of_the_source = || {
        let project = source.and_then(|its| state.prompt_project(its.extension, &its.source));
        project.map(ThreadTarget::from)
    };
    named.or_else(of_the_thread).or_else(of_the_source)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectChoice {
    pub id: ProjectId,
    pub name: String,
}

pub fn projects(index: &Index) -> Vec<ProjectChoice> {
    let mut last: BTreeMap<ProjectId, ThreadId> = BTreeMap::new();
    for (&thread, listed) in &index.threads {
        if let Some(project) = listed.target.project() {
            last.insert(project, thread);
        }
    }
    let mut projects: Vec<_> = index
        .state
        .projects
        .keys()
        .map(|&id| ProjectChoice {
            id,
            name: crate::project_name(index, id),
        })
        .collect();
    projects.sort_by_key(|project| {
        (
            std::cmp::Reverse(last.get(&project.id).copied()),
            project.name.to_lowercase(),
        )
    });
    projects
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub on: Where,
    pub name: String,
    pub about: String,
    pub refused: Option<String>,
}

pub fn places(
    index: &Index,
    target: impl Into<ThreadTarget>,
    last: Option<&Where>,
) -> [Vec<Place>; 3] {
    let target = target.into();
    let refused = |on: &Where| placement::may(index, target, on).err();
    let online = |on: &Where| {
        placement::matching(index, on)
            .iter()
            .any(|id| index.device(*id).is_there())
    };
    let place = |on: Where, about: String, refused: Option<String>| {
        let used_last = (last == Some(&on)).then(|| "Last used here".to_owned());
        let about = [Some(about).filter(|about| !about.is_empty()), used_last];
        let about: Vec<_> = about.into_iter().flatten().collect();
        Place {
            name: where_name(index, &on),
            on,
            about: about.join(". "),
            refused,
        }
    };

    let anywhere = Where::Anywhere;
    let why = refused(&anywhere);
    let anywhere = place(anywhere, "Picks whichever device is free".into(), why);

    let offered = index.tags_where(|its| its.is_offered);
    let tags = offered.into_iter().map(|tag| {
        let on = Where::Tag { tag };
        let could = placement::may(index, target, &on);
        let could = could.unwrap_or_else(|_| placement::matching(index, &on));
        let has = could
            .into_iter()
            .map(|id| name(index, id))
            .collect::<Vec<_>>();
        let why = refused(&on);
        let about = match online(&on) {
            true => has.join(", "),
            false => "None online".to_owned(),
        };
        place(on, about, why)
    });

    let one = computers(index, target, last).into_iter().map(|computer| {
        let on = Where::Computer {
            id: computer.worker,
        };
        let about = match computer.is_there {
            true => String::new(),
            false => "Offline".to_owned(),
        };
        let why =
            refused(&on).or_else(|| placement::can_start(index, computer.worker, target).err());
        place(on, about, why)
    });
    let one = one.collect();
    if index.workers.len() < 2 {
        return [vec![], vec![], one];
    }
    [vec![anywhere], tags.collect(), one]
}

fn about_its_agent(
    index: &Index,
    worker: DeviceId,
    profile: ProfileId,
    is_refused: bool,
    waits_for_its_key: bool,
) -> Option<String> {
    let its = Some(index.device(worker)).filter(|its| its.is_online())?;
    let harness = index.state.profiles.get(&profile)?.harness;
    let (agent, computer) = (harness.name(), name(index, worker));
    let is_coming = || format!("{computer} is still installing {agent}. That can take a minute.");
    match its.presence(harness) {
        Presence::Failed => {
            let why = its.agent(harness)?.why.as_ref()?;
            Some(format!("{agent} can't run on {computer} yet: {why}."))
        }
        _ if waits_for_its_key => Some(is_coming()),
        Presence::Unknown if !is_refused => None,
        Presence::Coming | Presence::Unknown => Some(is_coming()),
        Presence::Here | Presence::ComingOrFailed | Presence::Absent => None,
    }
}

fn is_only_missing_a_sign_in(
    index: &Index,
    target: ThreadTarget,
    profile: ProfileId,
    on: &Where,
) -> bool {
    let its = index.state.profiles.get(&profile);
    its.is_some_and(|its| its.account.is_signed_in_on_each_device())
        && placement::allows(&index.state, target, profile)
        && !is_signed_in_at(index, target, profile, on)
}

pub fn starts_in(index: &Index, target: impl Into<ThreadTarget>) -> String {
    let target = target.into();
    match target.is_chat() {
        true => "Chat".to_owned(),
        false => crate::project_name(index, target),
    }
}

pub fn signs_in_on(
    index: &Index,
    placing: (ThreadTarget, Wanted),
    profile: ProfileId,
    model: &str,
    on: &Where,
) -> Result<Option<DeviceId>, String> {
    let model = Some(model);
    match placement::pick_in(index, placing, profile, model, on) {
        Err(why) if !why.may_be_later() => {
            let waits =
                placement::pick_in_or_wait_for_a_sign_in(index, placing, profile, model, on);
            waits.map(Some).map_err(|_| sentence(&why.words))
        }
        _ => Ok(None),
    }
}

pub fn can_set_a_goal(index: &Index, listed: &Listed) -> bool {
    let summary = &listed.summary;
    let keeps_goals = |worker: &WorkerInfo| worker.threads.keeps_goals;
    let is_possible = index.workers.get(&listed.worker).is_some_and(keeps_goals);
    is_possible && summary.goal.is_none() && summary.archived.is_none()
}

pub fn prompt(index: &Index, listed: &Listed) -> String {
    let (summary, status) = (&listed.summary, &listed.status);
    if let Some(until) = status.your_message_goes_out_ms {
        return format!("Reply. It'll go out at {}", formatting::clock(until));
    }
    let Some(profile) = index.state.profiles.get(&summary.profile) else {
        return "Reply".to_owned();
    };
    let agent = profile.harness.short_name();
    match status.needs {
        Some(Needs::Answer) if summary.question.is_some() => format!("Answer {agent}"),
        _ => format!("Reply to {agent}"),
    }
}

pub fn notice(
    index: &Index,
    target: impl Into<ThreadTarget>,
    start: &Start,
    now: u64,
) -> Option<String> {
    let target = target.into();
    let on = start.on.as_ref()?;
    let project_name = crate::project_name(index, target);
    let worker = start.worker(index, target);
    let info = worker.and_then(|worker| index.workers.get(&worker));
    let computer = worker.map(|worker| name(index, worker)).unwrap_or_default();
    if let Some(profile) = start.profile {
        let choice = start.choice(index, target);
        let model = choice.as_ref().map(|choice| &*choice.model);
        let refused = placement::pick(index, target, profile, model, on).err();
        let gets_its_key = |id| placement::gets_its_key(index, id, profile);
        let may_be_later = refused.as_ref().is_some_and(|why| why.may_be_later());
        let waits_for_its_key = may_be_later && worker.is_some_and(gets_its_key);
        let refused = refused.filter(|_| !waits_for_its_key);
        let about_its_agent = worker
            .filter(|id| placement::runs(index, *id, target).is_ok())
            .filter(|id| placement::can_start(index, *id, target).is_ok())
            .filter(|_| refused.is_none() || is_only_missing_a_sign_in(index, target, profile, on))
            .and_then(|id| {
                about_its_agent(index, id, profile, refused.is_some(), waits_for_its_key)
            });
        let refused = refused.map(|why| format!("{why}."));
        let is_out = || out_of_usage(index, target, start, now);
        if let Some(said) = about_its_agent.or(refused).or_else(is_out) {
            return Some(said);
        }
    }
    if placement::has_checkout(info?, target) {
        let is_in_one = index.state.habitat_on(target, worker?) == HabitatKind::Sandbox;
        return is_in_one.then(|| "Runs in a sandbox.".to_owned());
    }
    Some(match on {
        Where::Computer { .. } => {
            format!("{project_name} isn't on {computer} yet. meh will clone it there first.")
        }
        Where::Tag { .. } => {
            let tag = where_name(index, on);
            format!(
                "{project_name} isn't on a free {tag} device yet. meh will clone it to {computer} first."
            )
        }
        Where::Anywhere => {
            format!(
                "{project_name} isn't on a free device yet. meh will clone it to {computer} first."
            )
        }
    })
}

fn names_by_command<'a>(all: impl Iterator<Item = (&'a String, String)>) -> Vec<(String, String)> {
    let mut by_command: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (command, name) in all {
        by_command.entry(command).or_default().push(name);
    }
    let all = by_command.into_iter();
    all.map(|(command, names)| (formatting::all(&names), command.clone()))
        .collect()
}

pub fn sign_outs(index: &Index, profile: ProfileId) -> Vec<(String, String)> {
    names_by_command(index.workers.iter().filter_map(|(id, info)| {
        let command = info.agents.sign_outs.get(&profile)?;
        Some((command, name(index, *id)))
    }))
}

pub fn sign_outs_on(index: &Index, worker: DeviceId) -> Vec<(String, String)> {
    let own = index.workers.get(&worker).into_iter();
    let own = own.flat_map(|info| &info.agents.sign_outs);
    names_by_command(own.filter_map(|(id, command)| {
        let profile = index.state.profiles.get(id)?;
        Some((command, profile.name.clone()))
    }))
}

pub fn is_anywhere(index: &Index, harness: Harness) -> bool {
    let mut all = index.workers.keys();
    all.any(|id| index.device(*id).presence(harness) == Presence::Here)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub profile: ProfileId,
    pub name: String,
    pub harness: Harness,
    pub account: String,
    pub room: Room,
    pub signed_in: bool,
}

pub fn what_removing_does(index: &Index, id: ProfileId) -> String {
    let its = index.state.profiles.get(&id);
    let key = its.and_then(|its| its.account.provider_key());
    let within = key.map(|key| provider_keys::agents_on(&index.state, key));
    let within = match within.unwrap_or_default().as_slice() {
        [] => String::new(),
        on => format!(" in {}", names(on)),
    };
    let last = last_of(index, id);
    let agent = match last.len() {
        0 => String::new(),
        many => {
            let that = if many == 1 { "that" } else { "those" };
            let of = names(&last);
            format!(" It's your last profile for {of}, so meh removes its copy of {that} too.")
        }
    };
    format!("Threads that use it{within} can't go any further.{agent}")
}

pub fn what_stays(account: &Account) -> &'static str {
    match account {
        Account::ChatGpt { .. } => "Your gateway signs out of ChatGPT.",
        Account::ApiKey { .. } | Account::Provider { .. } => {
            "Your gateway deletes its copy of the key."
        }
        Account::AgentPlatform { .. } => "Google Cloud stays signed in on your devices.",
        Account::OnDevice { .. } => "Nothing changes on your devices.",
        Account::Subscription { .. } => "The account stays signed in on your devices.",
    }
}

fn names(agents: &[Harness]) -> String {
    let names = agents.iter().map(|agent| agent.name().to_owned());
    crate::formatting::all(&names.collect::<Vec<_>>())
}

fn last_of(index: &Index, id: ProfileId) -> Vec<Harness> {
    let gone = index.state.with_the_same_key(id);
    let all = index.state.profiles.iter();
    let (gone, left): (Vec<_>, Vec<_>) = all.partition(|(id, _)| gone.contains(id));
    let stays = |agent| left.iter().any(|(_, its)| its.harness == agent);
    let agents: BTreeSet<_> = gone.iter().map(|(_, its)| its.harness).collect();
    let agents = agents.into_iter();
    agents
        .filter(|agent| !stays(*agent) && is_anywhere(index, *agent))
        .collect()
}

pub fn candidates(
    index: &Index,
    target: impl Into<ThreadTarget>,
    on: Option<&Where>,
    now: u64,
) -> (Vec<Candidate>, usize) {
    let target = target.into();
    let state = &index.state;
    let allowed: Vec<_> = match target.is_chat() {
        true => {
            let on = state.profiles_on();
            on.filter_map(|(id, _)| Some((*id, state.chat_of(*id)?.into())))
                .collect()
        }
        false => {
            let allowed = placement::allowed(state, target).into_iter();
            allowed.map(|id| (id, target)).collect()
        }
    };
    let there = on.and_then(|on| placement::may(index, target, on).ok());
    let is_off_there = |id: ProfileId| {
        let mut there = there.iter().flatten().peekable();
        there.peek().is_some() && there.all(|on| placement::why_off(index, Some(*on), id).is_some())
    };
    let hidden = state.profiles_on().count() - allowed.len();
    let mut there = allowed;
    there.retain(|(id, _)| !is_off_there(*id));
    there.retain(|(id, _)| placement::needs_a_model(index, *id).is_none());
    let mut candidates: Vec<_> = there
        .into_iter()
        .map(|(id, target)| {
            let profile = &index.state.profiles[&id];
            Candidate {
                profile: id,
                name: profile.name.clone(),
                harness: profile.harness,
                account: crate::formatting::pays_with(state, profile),
                room: index.profile(id, now).room.clone(),
                signed_in: on.is_none_or(|on| is_signed_in_at(index, target, id, on)),
            }
        })
        .collect();
    by_room(&mut candidates);
    (candidates, hidden)
}

fn by_room(candidates: &mut [Candidate]) {
    candidates.sort_by(|a, b| {
        let out = |c: &Candidate| c.room.is_out();
        out(a)
            .cmp(&out(b))
            .then(b.room.rank().total_cmp(&a.room.rank()))
    });
}

fn out_of_usage(index: &Index, target: ThreadTarget, start: &Start, now: u64) -> Option<String> {
    let id = start.profile?;
    let model = start.choice(index, target).map(|its| its.model);
    let its = index.profile(id, now);
    let room = its.room_with(model.as_deref().unwrap_or_default());
    let name = &index.state.profiles.get(&id)?.name;
    let others = another_has_room(index, target, start, now);
    crate::limits::notice(name, room, others, now)
}

pub fn another_has_room(
    index: &Index,
    target: impl Into<ThreadTarget>,
    start: &Start,
    now: u64,
) -> bool {
    let target = target.into();
    let (all, _) = candidates(index, target, start.on.as_ref(), now);
    all.iter().any(|other| {
        Some(other.profile) != start.profile && other.signed_in && !other.room.is_out()
    })
}

pub fn is_signed_in_at(
    index: &Index,
    target: impl Into<ThreadTarget>,
    profile: ProfileId,
    on: &Where,
) -> bool {
    let target = target.into();
    let may = placement::may(index, target, on).unwrap_or_default();
    may.into_iter()
        .any(|worker| placement::is_ready(index, target, worker, profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        agents::turning_on,
        models::tests::{chosen, model},
        sidebar::tests::Bench,
    };
    use meh_link::{
        api::{
            AgentFailure, AgentsThere, ProjectsThere, WorkerInfo,
            agents::{ModelsOf, Offered},
            devices::DeviceState,
            extensions::{DeviceScope, ExtensionThere},
            settings::Change,
            threads::ThreadsThere,
        },
        disruption::would_stop,
        habitat::Sandboxes,
        keys::DeviceKey,
        pairing::DeviceKind,
        placement::PlacementErrorKind,
        shared::{Device, Profile, Project, ProviderKey},
    };
    use meh_proto::{
        event::Archived,
        extension::{InstalledExtension, Package, Works},
        goal::Goal,
        id::{ChatId, KeyId, MessageId},
        profile::Account,
        quota::Reading,
    };
    use meh_testing::PatchSummary as _;
    use serde_json::json;
    use std::collections::BTreeSet;

    const NOW: u64 = 1_797_300_000_000;

    fn notice(index: &Index, project: ProjectId, start: &Start) -> Option<String> {
        super::notice(index, project, start, NOW)
    }

    #[test]
    fn a_goal_can_be_set_where_there_is_none_and_the_device_keeps_them() {
        let mut bench = Bench::new();
        let plain = bench.thread("Plain", |_| {});
        let has_one = bench.thread("Has one", |summary| {
            let id = MessageId::made_at(1);
            summary.goal = Some(Goal::new(id, "all tests pass".into(), NOW));
        });
        let archived = bench.thread("Archived", |summary| {
            summary.archived = Some(Archived::ByHand);
        });
        let can = |bench: &Bench, id| can_set_a_goal(&bench.index, &bench.index.threads[&id]);
        assert!(!can(&bench, plain), "its mehd is older");
        bench.device_is(|worker| worker.threads.keeps_goals = true);
        assert!(can(&bench, plain));
        assert!(!can(&bench, has_one) && !can(&bench, archived));
    }

    #[test]
    fn what_came_back_while_you_typed_stays_above_it() {
        for (draft, shown, typed, all) in [
            ("Hel", "Hel", "Hello", "Hello"),
            ("Yes\n\nHel", "Hel", "Hello", "Yes\n\nHello"),
            ("Yes", "", "Hello", "Yes\n\nHello"),
            ("Another", "Hel", "Hello", "Hello"),
        ] {
            assert_eq!(catches_up(draft, shown, typed), all);
        }
    }

    #[test]
    fn words_that_went_leave_what_was_typed_after_them() {
        assert_eq!(without("Yes ", "Yes"), "");
        assert_eq!(without("Yes", "Yes\n\nAnd this"), "And this");
        assert_eq!(without("Yes", "Yes and this"), "and this");
        assert_eq!(without("Yes", "Yesterday"), "Yesterday");
        assert_eq!(without("Yes", "No"), "No");
    }

    #[test]
    fn every_tag_that_narrows_it_down_can_be_picked_and_an_extensions_goes_by_its_name() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let phone = "own:phone".to_owned();
        let ours =
            json!({"api": 11, "name": "iPhone", "icon": "smartphone", "server": {"check": true}});
        let manifest = json!({"name": "phone", "extensions": {"tools.meh": ours}});
        let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
        bench.index.state.extensions.insert(phone.clone(), kept);
        let mut add = |name: &str, tags: &[&str], works| {
            let there = ExtensionThere {
                works,
                ..ExtensionThere::default()
            };
            let mut info = WorkerInfo {
                online: true,
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                ..WorkerInfo::default()
            };
            info.projects.has.insert(project);
            info.extensions.checked = Some([(phone.clone(), there)].into());
            add_computer(&mut bench, name, info)
        };
        add("atlas", &["linux", "arm64"], Works::Unknown);
        let studio = add("studio", &["mac", "arm64"], Works::READY);
        let offered = |bench: &Bench| {
            let [_, tags, _] = places(&bench.index, project, None);
            let tags = tags.into_iter().map(|its| (its.name, its.about));
            tags.collect::<Vec<_>>()
        };
        let line = |name: &str, about: &str| (name.to_owned(), about.to_owned());
        let expected = [
            line("linux", "atlas"),
            line("mac", "studio"),
            line("iPhone", "studio"),
        ];
        assert_eq!(offered(&bench), expected, "both are arm64");

        let its = bench.index.state.devices.get_mut(&studio).unwrap();
        its.no_threads = true;
        assert_eq!(offered(&bench), [], "only atlas takes threads");
    }

    #[test]
    fn a_thread_that_continues_another_starts_as_that_one_was() {
        let mut bench = Bench::new();
        let project = bench.project;
        let claude = add_profile(&mut bench, 1, "Claude");
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.projects.has.insert(project);
        info.agents.profiles.insert(claude);
        info.agents.installed = vec![Harness::ClaudeCode.name().into()];
        add_computer(&mut bench, "lab", info.clone());
        bench.worker = add_computer(&mut bench, "atlas", info);
        let worker = bench.worker;
        let thread = bench.thread("Fix the race", |summary| {
            summary.profile = claude;
            summary.archived = Some(meh_proto::event::Archived::Merged);
            summary.expired_at_ms = Some(1);
        });
        let (its, start) = Start::after(&bench.index, thread).unwrap();
        assert_eq!(its, project.into());
        let summary = &bench.index.threads[&thread].summary;
        assert_eq!(start.profile, Some(summary.profile));
        assert_eq!(start.model.as_ref(), Some(&summary.choice));
        assert_eq!(start.on, Some(Where::Computer { id: worker }));
    }

    #[test]
    fn a_prompt_opens_where_its_thread_is_also_in_a_chat() {
        let mut bench = Bench::new();
        let room = bench.chats_in(None);
        let chat = bench.chat(room, "Plan the trip");
        let (_, space) = bench.space("Home");
        let thread = bench.thread("Fix the login", |_| {});
        let opens = |project, thread| prompt_target(&bench.index, project, thread, None);
        let project = bench.project;
        assert_eq!(opens(None, Some(chat)), Some(room.into()));
        assert_eq!(opens(None, Some(thread)), Some(project.into()));
        assert_eq!(opens(None, Some(space)), None);
        assert_eq!(opens(Some(project), Some(chat)), Some(project.into()));
        assert_eq!(opens(Some(room.as_project()), None), Some(room.into()));
        assert_eq!(opens(Some(ProjectId::made_at(99)), None), None);
    }

    #[test]
    fn a_new_thread_takes_the_last_project_or_the_only_one_and_never_guesses() {
        let [a, b, gone] = [1, 2, 3].map(|n| ThreadTarget::from(ProjectId::made_at(n)));
        assert_eq!(likely_target([a, b], Some(b)), Some(b));
        assert_eq!(likely_target([a, b], None), None);
        assert_eq!(likely_target([a, b], Some(gone)), None);
        assert_eq!(likely_target([a], Some(gone)), Some(a));
        assert_eq!(likely_target([], Some(gone)), None);
        let b = ThreadTarget::from(ChatId::made_at(2));
        assert_eq!(likely_target([a, b], None), Some(a));
        assert_eq!(likely_target([a, b], Some(b)), Some(b));
        assert_eq!(likely_target([b], None), Some(b));

        let mut state = State::default();
        let space_only = ChatId::made_at(1);
        let with_profile = ChatId::made_at(2);
        state.chats.insert(
            space_only,
            meh_link::shared::ChatRoom {
                group: Some("Personal".into()),
                ..Default::default()
            },
        );
        state
            .chats
            .insert(with_profile, meh_link::shared::ChatRoom::default());
        state.profiles.insert(
            ProfileId::made_at(1),
            meh_link::shared::Profile {
                name: "Codex".into(),
                harness: Harness::Codex,
                account: Account::key("sk-1234"),
                group: None,
            },
        );
        assert_eq!(
            likely_target(targets(&state), None),
            Some(with_profile.into())
        );
    }

    fn add_computer(bench: &mut Bench, name: &str, info: WorkerInfo) -> DeviceId {
        let id = DeviceId::made_at(100 + bench.index.workers.len() as u64);
        let key = DeviceKey::generate().public();
        let device = Device::new(name.into(), DeviceKind::Computer, key);
        bench.index.state.devices.insert(id, device);
        bench.index.workers.insert(id, info);
        id
    }

    fn add_profile(bench: &mut Bench, n: u64, name: &str) -> ProfileId {
        let id = ProfileId::made_at(n);
        let account = Account::Subscription {
            email: Some(format!("{name}@acme.dev")),
            plan: None,
            organization: None,
        };
        let profile = Profile {
            name: name.into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        bench.index.state.profiles.insert(id, profile);
        id
    }

    #[test]
    fn a_profile_of_any_group_can_chat_and_decides_which_chats_its_in() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let home = add_profile(&mut bench, 1, "Home");
        let work = add_profile(&mut bench, 2, "Work");
        let of_work = bench.index.state.profiles.get_mut(&work).unwrap();
        of_work.group = Some("Work".into());
        assert_eq!(recent_defaults::chats(&bench.index, Some(home)), None);
        let (own, of_work) = (bench.chats_in(None), bench.chats_in(Some("Work")));
        let info = WorkerInfo {
            online: true,
            threads: ThreadsThere {
                knows_chats: true,
                ..ThreadsThere::default()
            },
            agents: AgentsThere {
                profiles: [work].into(),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        let laptop = add_computer(&mut bench, "laptop", info);

        let usual = |picked| recent_defaults::chats(&bench.index, picked);
        assert_eq!(usual(Some(home)), Some(own));
        assert_eq!(usual(Some(work)), Some(of_work));
        assert_eq!(usual(None), Some(of_work), "only Work is signed in");

        let (offered, hidden) = candidates(&bench.index, own, None, NOW);
        let offered: BTreeSet<_> = offered.iter().map(|it| it.profile).collect();
        assert_eq!((offered, hidden), ([home, work].into(), 0));

        let start = Start::usual(&bench.index, of_work, None);
        assert_eq!(start.profile, Some(work));
        assert_eq!(start.on, Some(Where::Computer { id: laptop }));
        let shown = projects(&bench.index);
        assert_eq!(shown.len(), 1, "chats aren't listed as projects");
    }

    #[test]
    fn a_new_project_starts_where_its_folder_is_even_if_thats_heard_late() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        bench.index.threads.clear();
        let id = add_profile(&mut bench, 1, "Claude");
        let info = || WorkerInfo {
            online: true,
            agents: AgentsThere {
                profiles: [id].into(),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        let laptop = add_computer(&mut bench, "DF7", info());
        let workstation = add_computer(&mut bench, "workstation", info());
        let project = ProjectId::made_at(77);
        let at = |id| Some(Where::Computer { id });

        let mut start = Start::usual(&bench.index, project, None);
        assert_eq!(start.on, at(laptop), "nobody has said where it is");
        let shared = meh_link::shared::Project {
            remote: Some("git@x:y.git".into()),
            ..Default::default()
        };
        bench.index.state.projects.insert(project, shared);
        start.complete(&bench.index, project, None);
        let there = bench.index.workers.get_mut(&workstation).unwrap();
        there.projects.has.insert(project);
        assert!(start.complete(&bench.index, project, None));
        assert_eq!(start.on, at(workstation));
        assert!(!start.complete(&bench.index, project, None), "it settles");

        let mut picked = start.clone();
        picked.pick_place(Where::Computer { id: laptop });
        assert!(!picked.complete(&bench.index, project, None));
        assert_eq!(picked.on, at(laptop), "you said so");

        let last = Where::Computer { id: laptop };
        let mut used = Start::usual(&bench.index, project, Some(&last));
        assert!(!used.complete(&bench.index, project, Some(&last)));
        assert_eq!(used.on, at(laptop), "you used it last");
    }

    #[test]
    fn a_profile_waits_for_a_sign_in_only_when_no_device_that_may_have_it_does() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let id = add_profile(&mut bench, 1, "work");
        assert!(
            !bench.index.profile(id, NOW).needs_sign_in,
            "no device to sign in on"
        );
        let first = add_computer(&mut bench, "linux-01", WorkerInfo::default());
        add_computer(&mut bench, "linux-02", WorkerInfo::default());
        assert!(bench.index.profile(id, NOW).needs_sign_in);
        let info = bench.index.workers.get_mut(&first).unwrap();
        info.agents.profiles.insert(id);
        assert!(!bench.index.profile(id, NOW).needs_sign_in);
        bench
            .index
            .workers
            .get_mut(&first)
            .unwrap()
            .agents
            .profiles
            .clear();
        for device in bench.index.state.devices.values_mut() {
            device.group = Some("Home".into());
        }
        assert!(
            bench.index.profile(id, NOW).needs_sign_in,
            "Home projects can use it"
        );
        let profile = bench.index.state.profiles.get_mut(&id).unwrap();
        profile.group = Some("Work".into());
        assert!(
            !bench.index.profile(id, NOW).needs_sign_in,
            "no device may have it"
        );
    }

    #[test]
    fn a_missing_git_is_not_an_agent_that_is_missing() {
        let info = with_a_failure(Harness::Codex, "git is missing");
        assert_eq!(
            info.device_problems().collect::<Vec<_>>(),
            ["git is missing"]
        );
        let failures: Vec<_> = info.agent_failures().collect();
        let its = state(&info);
        assert_eq!(its.agent(Harness::Codex).unwrap().problems, failures);
        assert_eq!(its.why_an_agent_is_missing(), Some(failures[0].as_str()));
        let why = its.agent(Harness::Codex).unwrap().why.as_deref();
        assert_eq!(why, Some("no network"));
        assert!(its.agent(Harness::ClaudeCode).unwrap().problems.is_empty());
    }

    fn state(info: &WorkerInfo) -> DeviceState {
        let (mut index, id) = (Index::default(), DeviceId::made_at(1));
        index.workers.insert(id, info.clone());
        index.device(id).into_owned()
    }

    fn with_a_failure(harness: Harness, about_the_device: &str) -> WorkerInfo {
        let failure = AgentFailure {
            why: "no network".into(),
            is_outdated: false,
            is_given: false,
        };
        WorkerInfo {
            online: true,
            problems: vec!["as an older mehd says it".into(), about_the_device.into()],
            agents: AgentsThere {
                installing: Some(vec![harness.name().into()]),
                failed_agents: Some([(harness.name().into(), failure)].into()),
                problems_about_agents: 1,
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        }
    }

    #[test]
    fn what_an_older_mehd_says_is_shown_and_nothing_more() {
        let said = ["Codex isn't installed yet: no network", "git is missing"];
        let sent = serde_json::json!({
            "online": true, "installing": ["Codex"], "problems": said,
        });
        let info: WorkerInfo = serde_json::from_value(sent).unwrap();
        assert_eq!(info.all_problems().collect::<Vec<_>>(), said);
        assert_eq!(info.agent_failures().next(), None);
        let its = state(&info);
        assert_eq!(its.agent(Harness::Codex).unwrap().problems, said);
        assert_eq!(its.presence(Harness::Codex), Presence::ComingOrFailed);
        assert_eq!(
            its.why_an_agent_is_missing(),
            Some(said[0]),
            "so it can't say to wait"
        );
    }

    #[test]
    fn an_agent_thats_off_is_offered_nowhere_and_not_counted_as_hidden() {
        let mut bench = Bench::new();
        let project = bench.project;
        let work = add_profile(&mut bench, 1, "Work");
        let codex = add_profile(&mut bench, 2, "Codex");
        let its = bench.index.state.profiles.get_mut(&codex).unwrap();
        its.harness = Harness::Codex;
        bench.turn_off(Harness::ClaudeCode);
        let (offered, hidden) = candidates(&bench.index, project, None, NOW);
        let offered: Vec<_> = offered.iter().map(|it| it.profile).collect();
        assert_eq!((offered, hidden), (vec![codex], 0));
        let start = Start::usual(&bench.index, project, None);
        assert_eq!(start.profile, Some(codex));
        let (on, off) = (codex, work);
        assert!(turning_on(&bench.index, on).is_none() && turning_on(&bench.index, off).is_some());
        let its = bench.thread("Fix it", |summary| summary.patch("running", true));
        bench.index.threads.get_mut(&its).unwrap().summary.profile = work;
        let agents: Vec<_> = bench.index.state.agents_on().collect();
        assert_eq!(agents, [Harness::Codex, Harness::Antigravity]);

        bench.index.state.extensions_off.clear();
        let extension = |of: Harness| of.slug().to_owned();
        let turned_off = |of| Change::TurnExtension {
            extension: extension(of),
            on: false,
        };
        let only_on = |devices: &[DeviceId]| Change::RunExtensionOn {
            extension: extension(Harness::ClaudeCode),
            from: DeviceScope::EVERY,
            runs_on: DeviceScope::only(devices.iter().copied()),
        };
        let [there, far] =
            ["there", "far"].map(|name| add_computer(&mut bench, name, WorkerInfo::default()));
        bench.index.threads.get_mut(&its).unwrap().worker = there;
        let stops = |change: Change| would_stop(&bench.index, &change, NOW);
        assert_eq!(stops(turned_off(Harness::ClaudeCode)), 1);
        assert_eq!(stops(turned_off(Harness::Codex)), 0);
        assert_eq!([stops(only_on(&[])), stops(only_on(&[there]))], [1, 0]);

        let only = DeviceScope::only([there]);
        let runs_on = &mut bench.index.state.runs_on;
        runs_on.insert(extension(Harness::ClaudeCode), only);
        let offers = |id| {
            let (all, _) = candidates(&bench.index, project, Some(&Where::Computer { id }), NOW);
            all.iter().any(|it| it.profile == work)
        };
        assert!(offers(there) && !offers(far));
    }

    #[test]
    fn a_project_that_was_just_added_gets_its_profile_as_soon_as_it_has_one() {
        let mut bench = Bench::new();
        let project = bench.project;
        let profiles = std::mem::take(&mut bench.index.state.profiles);
        let mut start = Start::usual(&bench.index, project, None);
        assert_eq!(start.profile, None);
        assert!(!start.complete(&bench.index, project, None), "nothing new");
        let on = start.on.clone();

        bench.index.state.profiles = profiles;
        let added = add_profile(&mut bench, 1, "a");
        assert!(start.complete(&bench.index, project, None));
        assert_eq!(
            start,
            Start {
                on,
                profile: Some(added),
                ..Start::default()
            }
        );
        add_profile(&mut bench, 2, "b");
        assert!(
            !start.complete(&bench.index, project, None),
            "it was there already"
        );
    }

    fn started(bench: &mut Bench, project: ProjectId, profile: ProfileId, worker: DeviceId) {
        let thread = bench.thread("Before", |_| {});
        let listed = bench.index.threads.get_mut(&thread).unwrap();
        (listed.target, listed.worker) = (project.into(), worker);
        listed.summary.profile = profile;
    }

    fn in_group(bench: &mut Bench, project: ProjectId, group: &str) {
        let projects = &mut bench.index.state.projects;
        projects.get_mut(&project).unwrap().group = Some(group.into());
    }

    #[test]
    fn starts_with_what_the_project_used_last() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        bench.index.threads.clear();
        let project = bench.project;
        let here = || WorkerInfo {
            online: true,
            tags: ["linux".to_owned()].into(),
            projects: ProjectsThere {
                has: [project].into(),
                ..ProjectsThere::default()
            },
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", here());
        let build = add_computer(&mut bench, "build", here());
        let (first, second) = (
            add_profile(&mut bench, 1, "a"),
            add_profile(&mut bench, 2, "b"),
        );
        let at = |id| Where::Computer { id };
        let starts = |bench: &Bench, last: Option<&Where>| {
            let start = Start::usual(&bench.index, project, last);
            (start.on.unwrap(), start.profile.unwrap())
        };
        assert_eq!(starts(&bench, None), (at(atlas), first));
        started(&mut bench, project, second, build);
        assert_eq!(starts(&bench, None), (at(build), second), "from any app");
        assert_eq!(starts(&bench, Some(&at(atlas))).0, at(atlas), "from here");
        let linux = Where::Tag {
            tag: "linux".into(),
        };
        assert_eq!(starts(&bench, Some(&linux)).0, linux);

        bench.index.workers.get_mut(&build).unwrap().online = false;
        assert_eq!(starts(&bench, None).0, at(atlas), "it's off");
        bench.index.workers.get_mut(&build).unwrap().online = true;
        let group = Some("Work".to_owned());
        let devices = &mut bench.index.state.devices;
        devices.get_mut(&build).unwrap().group = group.clone();
        bench.index.state.profiles.get_mut(&second).unwrap().group = group;
        assert_eq!(
            starts(&bench, None),
            (at(atlas), first),
            "both are for Work"
        );
        in_group(&mut bench, project, "Work");
        assert_eq!(starts(&bench, None), (at(build), second));
    }

    #[test]
    fn another_project_keeps_only_what_you_picked_and_it_can_use() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        bench.index.threads.clear();
        let (first, second) = (bench.project, ProjectId::made_at(2));
        let info = |projects: &[ProjectId]| WorkerInfo {
            online: true,
            projects: ProjectsThere {
                has: projects.iter().copied().collect(),
                ..ProjectsThere::default()
            },
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", info(&[first, second]));
        let build = add_computer(&mut bench, "build", info(&[first]));
        let (a, b) = (
            add_profile(&mut bench, 1, "a"),
            add_profile(&mut bench, 2, "b"),
        );
        let own = bench.index.state.projects[&first].clone();
        bench.index.state.projects.insert(second, own);
        started(&mut bench, first, a, atlas);
        started(&mut bench, second, b, atlas);
        let at = |id| Some(Where::Computer { id });

        let start = Start::usual(&bench.index, first, None);
        assert_eq!((start.on.clone(), start.profile), (at(atlas), Some(a)));
        let moved = start.for_project(&bench.index, second, None);
        assert_eq!(moved.profile, Some(b), "nobody picked the other one");

        let mut picked = start.clone();
        picked.pick_profile(a);
        picked.pick_place(Where::Computer { id: build });
        let moved = picked.for_project(&bench.index, second, None);
        assert_eq!(moved.profile, Some(a), "you picked it");
        assert_eq!(moved.on, at(atlas), "it isn't on the one you picked");
        assert_eq!(
            moved.picked,
            Picked {
                on: false,
                profile: true
            }
        );

        let its = bench.index.state.profiles.get_mut(&a).unwrap();
        its.group = Some("Work".into());
        let moved = picked.for_project(&bench.index, second, None);
        assert_eq!(moved.profile, Some(b), "it's for other projects");
    }

    #[test]
    fn projects_you_worked_in_last_come_first() {
        let mut bench = Bench::new();
        let own = bench.index.state.projects[&bench.project].clone();
        let (web, docs) = (ProjectId::made_at(2), ProjectId::made_at(3));
        for (id, name) in [(web, "web"), (docs, "docs")] {
            let project = meh_link::shared::Project {
                name: name.into(),
                ..own.clone()
            };
            bench.index.state.projects.insert(id, project);
        }
        bench.thread("In api-server", |_| {});
        let all = projects(&bench.index);
        let names: Vec<_> = all.iter().map(|project| project.name.as_str()).collect();
        assert_eq!(names, ["api-server", "docs", "web"]);
    }

    #[test]
    fn chips_give_up_words_in_order() {
        let width = |fit| match fit {
            Fit::Full => 400.0,
            Fit::IconForPlace => 280.0,
            Fit::LogoForProfile => 200.0,
            Fit::ModelAlone => 150.0,
            Fit::One => 90.0,
        };
        let fits = [500.0, 399.0, 200.0, 199.0, 120.0, 10.0].map(|room| Fit::into(room, width));
        assert_eq!(
            fits,
            [
                Fit::Full,
                Fit::IconForPlace,
                Fit::LogoForProfile,
                Fit::ModelAlone,
                Fit::One,
                Fit::One
            ]
        );
    }

    #[test]
    fn the_chips_narrow_each_other() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let (work, home) = (
            add_profile(&mut bench, 1, "Work Claude"),
            add_profile(&mut bench, 2, "Claude"),
        );
        let info = |online, projects: &[ProjectId]| WorkerInfo {
            online,
            tags: ["linux".to_owned()].into(),
            projects: ProjectsThere {
                has: projects.iter().copied().collect(),
                ..ProjectsThere::default()
            },
            agents: AgentsThere {
                profiles: [work, home].into(),
                installed: vec!["Codex".into()],
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", info(true, &[project]));
        let [anywhere, tags, only] = places(&bench.index, project, None);
        assert_eq!((anywhere, tags), (vec![], vec![]), "it's all one device");
        assert_eq!(only.len(), 1);
        let lab = add_computer(&mut bench, "lab-box", info(true, &[]));
        let gpu = add_computer(&mut bench, "gpu-01", info(false, &[]));
        bench
            .index
            .workers
            .get_mut(&gpu)
            .unwrap()
            .tags
            .insert("gpu".into());
        let [_, _, all] = places(&bench.index, project, None);
        let refused: Vec<_> = all.into_iter().map(|p| p.refused.is_some()).collect();
        assert_eq!(refused, [false, true, true], "the others can't clone it");
        bench.index.state.projects.get_mut(&project).unwrap().remote = Some("git@x:y.git".into());
        let lab_box = bench.index.state.devices.get_mut(&lab).unwrap();
        lab_box.tags.insert("fast".into());
        lab_box.group = Some("Work".into());

        let of = |bench: &Bench, last: &Where| {
            let all = places(&bench.index, project, Some(last));
            all.into_iter()
                .flatten()
                .map(|p| (p.name, p.refused.unwrap_or(p.about)))
                .collect::<Vec<_>>()
        };
        let line = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            of(&bench, &Where::Computer { id: atlas }),
            [
                line("Anywhere", "Picks whichever device is free"),
                line("fast", "Every fast device is for another group's projects"),
                line("gpu", "None online"),
                line("atlas", "Last used here"),
                line("lab-box", "lab-box is only for Work projects"),
                line("gpu-01", "Offline"),
            ]
        );
        in_group(&mut bench, project, "Work");
        bench.index.state.profiles.get_mut(&work).unwrap().group = Some("Work".into());
        let fast = Where::Tag { tag: "fast".into() };
        assert_eq!(
            of(&bench, &fast)[1..],
            [
                line("fast", "lab-box. Last used here"),
                line("gpu", "None online"),
                line("atlas", ""),
                line("lab-box", ""),
                line("gpu-01", "Offline"),
            ]
        );
        let on = Where::Computer { id: lab };
        let (offered, hidden) = candidates(&bench.index, project, Some(&on), NOW);
        assert_eq!((offered.len(), hidden), (2, 0));
        let start = |on, profile| Start {
            on: Some(on),
            profile: Some(profile),
            ..Start::default()
        };
        let tag = fast;
        assert_eq!(
            start(tag.clone(), work).worker(&bench.index, project),
            Some(lab)
        );
        let said = notice(&bench.index, project, &start(tag, work)).unwrap();
        assert!(
            said.ends_with("isn't on a free fast device yet. meh will clone it to lab-box first."),
            "{said}"
        );
        let said = notice(
            &bench.index,
            project,
            &start(Where::Computer { id: gpu }, home),
        );
        assert_eq!(said.as_deref(), Some("gpu-01 is offline."));
        assert_eq!(
            notice(&bench.index, project, &start(Where::Anywhere, home)),
            None
        );
    }

    #[test]
    fn a_new_thread_says_it_runs_in_a_sandbox_only_where_it_does() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let shared = Project {
            remote: Some("https://github.com/acme/api.git".into()),
            ..Project::default()
        };
        bench.index.state.projects.insert(project, shared);
        bench.index.state.habitat = HabitatKind::Sandbox;
        let claude = add_profile(&mut bench, 1, "Claude");
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.projects.has.insert(project);
        info.agents.profiles.insert(claude);
        info.agents.installed = vec![Harness::ClaudeCode.name().into()];
        let mac = add_computer(&mut bench, "mac", info.clone());
        info.habitats.sandboxes = Some(Sandboxes::Ready);
        info.habitats.signed_in_for_sandboxes.insert(claude);
        info.tags.insert("gpu".into());
        let linux = add_computer(&mut bench, "linux", info);
        let device = bench.index.state.devices.get_mut(&mac).unwrap();
        device.habitat = Some(HabitatKind::Worktree);
        let said = |on| {
            let start = Start {
                on: Some(on),
                profile: Some(claude),
                ..Start::default()
            };
            notice(&bench.index, project, &start)
        };
        let in_one = Some("Runs in a sandbox.".to_owned());
        assert_eq!(said(Where::Computer { id: mac }), None);
        assert_eq!(said(Where::Computer { id: linux }), in_one);
        assert_eq!(said(Where::Tag { tag: "gpu".into() }), in_one);
    }

    #[test]
    fn says_why_an_agent_cant_run_before_a_thread_goes_there() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let claude = add_profile(&mut bench, 1, "Claude");
        let mut failing = with_a_failure(Harness::ClaudeCode, "git is missing");
        failing.agents.own_sign_ins = Some(BTreeMap::new());
        let atlas = add_computer(&mut bench, "atlas", failing);
        let lab = add_computer(&mut bench, "lab", WorkerInfo::default());
        let said = |bench: &Bench, on: &Where| {
            let start = Start {
                on: Some(on.clone()),
                profile: Some(claude),
                ..Start::default()
            };
            notice(&bench.index, project, &start)
        };
        fn of(bench: &mut Bench, id: DeviceId) -> &mut WorkerInfo {
            bench.index.workers.get_mut(&id).unwrap()
        }
        let on_atlas = Where::Computer { id: atlas };
        let none_there = "api-server isn't on atlas, and has no remote to clone it from.";
        assert_eq!(said(&bench, &on_atlas).as_deref(), Some(none_there));
        for id in [atlas, lab] {
            of(&mut bench, id).projects.has.insert(project);
        }
        let why = Some("Claude Code can't run on atlas yet: no network.".to_owned());
        assert_eq!(said(&bench, &on_atlas), why, "and nobody can sign in");
        for id in [atlas, lab] {
            of(&mut bench, id).agents.profiles.insert(claude);
        }
        for on in [&on_atlas, &Where::Anywhere] {
            assert_eq!(said(&bench, on), why);
        }
        of(&mut bench, lab).online = true;
        assert_eq!(said(&bench, &Where::Anywhere), None, "lab can");

        of(&mut bench, atlas).agents.failed_agents = Some(BTreeMap::new());
        let coming = "atlas is still installing Claude Code. That can take a minute.";
        assert_eq!(said(&bench, &on_atlas).as_deref(), Some(coming));
        of(&mut bench, atlas).agents.installed = vec!["Claude Code".into()];
        assert_eq!(said(&bench, &on_atlas), None);
    }

    #[test]
    fn one_whose_key_is_on_its_way_can_start() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let claude = add_profile(&mut bench, 1, "Claude");
        let its = bench.index.state.profiles.get_mut(&claude).unwrap();
        its.account = Account::key("sk-ant-4f2a");
        let agent = Harness::ClaudeCode;
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.projects.has.insert(project);
        info.agents.installing = Some(vec![agent.name().to_owned()]);
        info.agents.failed_agents = Some(BTreeMap::new());
        let atlas = add_computer(&mut bench, "atlas", info);
        let on = Where::Computer { id: atlas };
        let said = |bench: &Bench| {
            let start = Start {
                on: Some(on.clone()),
                profile: Some(claude),
                ..Start::default()
            };
            let as_picked = (project.into(), Wanted::AS_PICKED);
            let refused = signs_in_on(&bench.index, as_picked, claude, "", &on).err();
            (notice(&bench.index, project, &start), refused)
        };
        let missing = "Claude isn't signed in on atlas";
        assert_eq!(said(&bench).0, Some(format!("{missing}.")));
        assert!(said(&bench).1.is_some());

        let id = agent.slug().to_owned();
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        bench.index.state.extensions.insert(id.clone(), kept);
        bench.index.state.agents_wanted.insert(id);
        assert!(said(&bench).1.is_some(), "it never gets the key");
        let there = &mut bench.index.workers.get_mut(&atlas).unwrap().agents;
        there.keys_lent.insert(claude);
        let coming = "atlas is still installing Claude Code. That can take a minute.";
        assert_eq!(said(&bench), (Some(coming.to_owned()), None));
        for installed in [vec![agent.name().to_owned()], vec![]] {
            let there = &mut bench.index.workers.get_mut(&atlas).unwrap().agents;
            (there.installing, there.installed) = (Some(vec![]), installed);
            assert_eq!(said(&bench), (Some(coming.to_owned()), None));
        }
        let there = &mut bench.index.workers.get_mut(&atlas).unwrap().agents;
        there.refused.insert(claude);
        assert_eq!(said(&bench).0, Some(format!("{missing}.")));
    }

    #[test]
    fn an_agent_elsewhere_isnt_why_a_thread_is_refused() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        let project = bench.project;
        let claude = add_profile(&mut bench, 1, "Claude");
        let mut failing = with_a_failure(Harness::ClaudeCode, "git is missing");
        failing.agents.own_sign_ins = Some(BTreeMap::new());
        failing.projects.has.insert(project);
        let ready = WorkerInfo {
            agents: AgentsThere {
                installed: vec!["Claude Code".into()],
                failed_agents: None,
                ..failing.clone().agents
            },
            ..failing.clone()
        };
        add_computer(&mut bench, "atlas", failing);
        let lab = add_computer(&mut bench, "lab", ready);
        let start = Start {
            on: Some(Where::Anywhere),
            profile: Some(claude),
            ..Start::default()
        };
        let said = |bench: &Bench| notice(&bench.index, project, &start).unwrap();
        assert_eq!(start.worker(&bench.index, project), Some(lab));
        assert_eq!(said(&bench), "Claude isn't signed in on any device.");

        let info = bench.index.workers.get_mut(&lab).unwrap();
        (info.online, info.agents.profiles) = (false, [claude].into());
        let away = "Every device where Claude is signed in is offline.";
        assert_eq!(said(&bench), away);

        let info = bench.index.workers.get_mut(&lab).unwrap();
        info.agents.profiles.clear();
        let its = |bench: &mut Bench, change: fn(&mut Profile)| {
            change(bench.index.state.profiles.get_mut(&claude).unwrap());
        };
        its(&mut bench, |its| its.group = Some("Work".into()));
        assert_eq!(said(&bench), "Claude is only for Work projects.");
        its(&mut bench, |its| {
            (its.group, its.account) = (None, Account::key("sk-1234"));
        });
        assert_eq!(said(&bench), "Claude isn't signed in on any device.");
    }

    #[test]
    fn a_first_thread_isnt_billed_when_a_plan_could_run_it() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        bench.index.threads.clear();
        let project = bench.project;
        let [billed, plan] = [1, 2].map(|n| add_profile(&mut bench, n, &format!("p{n}")));
        let profile = bench.index.state.profiles.get_mut(&billed).unwrap();
        profile.account = Account::on_device("bedrock");
        let both = WorkerInfo {
            online: true,
            projects: ProjectsThere {
                has: [project].into(),
                ..ProjectsThere::default()
            },
            agents: AgentsThere {
                profiles: [billed, plan].into(),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        let worker = add_computer(&mut bench, "atlas", both.clone());
        let first = |bench: &Bench| Start::usual(&bench.index, project, None).profile;
        assert_eq!(first(&bench), Some(plan));

        let only_billed = WorkerInfo {
            agents: AgentsThere {
                profiles: [billed].into(),
                ..both.clone().agents
            },
            ..both.clone()
        };
        bench.index.workers.insert(worker, only_billed);
        assert_eq!(first(&bench), Some(billed), "the plan isn't there");

        bench.index.workers.insert(worker, both);
        started(&mut bench, project, billed, worker);
        assert_eq!(first(&bench), Some(billed), "it's what you used last");
    }

    fn with_a_key() -> (Bench, KeyId, [ProfileId; 2]) {
        let mut bench = Bench::new();
        bench.index.threads.clear();
        bench.index.state.profiles.clear();
        let key = KeyId::made_at(1);
        let its = [(1, Harness::ClaudeCode), (2, Harness::Codex)].map(|(n, harness)| {
            let id = add_profile(&mut bench, n, "key");
            let its = bench.index.state.profiles.get_mut(&id).unwrap();
            its.account = Account::at_provider("acme", key, "sk-acme-4f2a");
            its.harness = harness;
            id
        });
        bench.index.state.keys.insert(key, ProviderKey::default());
        (bench, key, its)
    }

    fn offers(bench: &mut Bench, id: ProfileId, all: Vec<Offered>) {
        let said_by = BTreeSet::new();
        bench.index.models.insert(id, ModelsOf { said_by, all });
    }

    #[test]
    fn only_a_guess_moves_to_an_agent_that_can_run_what_is_on() {
        let (mut bench, key, [claude, other]) = with_a_key();
        let project = bench.project;
        let says = |bench: &Bench| provider_keys::no_model_is_on(&bench.index.state, claude);
        let guessed = Start::usual(&bench.index, project, None);
        let mut picked = guessed.clone();
        picked.pick_profile(claude);
        assert_eq!(
            guessed.profile,
            Some(claude),
            "the key shows, not a sign-in"
        );
        assert_eq!(says(&bench), "No model is on");

        offers(&mut bench, other, vec![model("some")]);
        let its = bench.index.state.keys.get_mut(&key).unwrap();
        its.models.insert("some".into());
        assert_eq!(says(&bench), "No model for Claude Code is on");
        let mut moved = guessed.clone();
        assert!(moved.complete(&bench.index, project, None));
        assert_eq!(moved.profile, Some(other));
        assert!(!moved.complete(&bench.index, project, None), "it's settled");
        assert!(
            !picked.complete(&bench.index, project, None),
            "a pick stays"
        );
        let mut with_a_model = guessed.clone();
        with_a_model.pick_model(chosen("gone", None));
        let before = with_a_model.clone();
        with_a_model.complete(&bench.index, project, None);
        assert_eq!(with_a_model, before, "so does the agent of a picked model");

        let worker = bench.worker;
        started(&mut bench, project, claude, worker);
        let usual = Start::usual(&bench.index, project, None);
        assert_eq!(usual.profile, Some(other), "what you used last can't start");
        offers(&mut bench, claude, vec![model("another")]);
        let usual = Start::usual(&bench.index, project, None);
        assert_eq!(usual.profile, Some(claude));
    }

    #[test]
    fn a_menu_has_exactly_the_agents_that_can_start() {
        let has = [None, Some(vec![]), Some(vec![model("some")])];
        for (first, second) in has.iter().flat_map(|a| has.iter().map(move |b| (a, b))) {
            for is_off in [false, true] {
                let (mut bench, key, both) = with_a_key();
                for (id, all) in both.into_iter().zip([first, second]) {
                    if let Some(all) = all {
                        offers(&mut bench, id, all.clone());
                    }
                }
                if is_off {
                    let its = bench.index.state.keys.get_mut(&key).unwrap();
                    its.off.insert(both[0]);
                }
                let project = bench.project;
                let (all, _) = candidates(&bench.index, project, None, NOW);
                let offered: Vec<_> = all.iter().map(|its| its.profile).collect();
                let can_start = |id: &ProfileId| {
                    let picked =
                        placement::pick(&bench.index, project, *id, None, &Where::Anywhere);
                    !picked.is_err_and(|its| its.why == PlacementErrorKind::NoModel)
                        && bench.index.state.is_on(*id)
                };
                let could: Vec<_> = both.into_iter().filter(can_start).collect();
                assert_eq!(offered, could, "{first:?} {second:?} {is_off}");
                let none = provider_keys::no_agent_has_a_model(&bench.index, key);
                assert_eq!(none, could.is_empty());
            }
        }
    }

    #[test]
    fn pickers_offer_the_projects_profiles_with_the_most_room_first() {
        let mut bench = Bench::new();
        let ids = [1, 2, 3, 4].map(|n| add_profile(&mut bench, n, &format!("p{n}")));
        for (id, used) in [(ids[0], 100.0), (ids[1], 80.0), (ids[2], 10.0)] {
            let reading = Reading {
                name: None,
                limit: "claude".into(),
                window: "5-hour".into(),
                used_percent: used,
                resets_at_ms: Some(NOW + 1000),
                as_of_ms: NOW,
            };
            bench.index.quotas.insert(id, vec![reading]);
        }
        let other = bench.index.state.profiles.get_mut(&ids[3]).unwrap();
        other.group = Some("Personal".into());
        let (candidates, hidden) = candidates(
            &bench.index,
            bench.project,
            Some(&Where::Computer { id: bench.worker }),
            NOW,
        );
        let names: Vec<_> = candidates.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((names, hidden), (vec!["p3", "p2", "p1"], 1));
        assert!(
            !candidates[0].signed_in,
            "nobody has signed in on that device"
        );
    }

    #[test]
    fn what_stops_a_thread_is_said_before_that_its_profile_is_out() {
        let mut bench = Bench::new();
        let id = add_profile(&mut bench, 1, "Work");
        let reading = Reading {
            name: None,
            limit: "claude".into(),
            window: "5-hour".into(),
            used_percent: 100.0,
            resets_at_ms: Some(NOW + 1000),
            as_of_ms: NOW,
        };
        bench.index.quotas.insert(id, vec![reading]);
        let info = WorkerInfo {
            online: true,
            projects: ProjectsThere {
                has: [bench.project].into(),
                ..ProjectsThere::default()
            },
            agents: AgentsThere {
                installed: vec!["Claude Code".into()],
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        let atlas = add_computer(&mut bench, "atlas", info);
        let start = Start {
            on: Some(Where::Computer { id: atlas }),
            profile: Some(id),
            ..Start::default()
        };
        let said = |bench: &Bench| notice(&bench.index, bench.project, &start).unwrap();
        let stops = said(&bench);
        assert!(stops.contains("signed in"), "{stops}");
        let info = bench.index.workers.get_mut(&atlas).unwrap();
        info.agents.profiles.insert(id);
        let out = said(&bench);
        assert!(out.starts_with("Work is out of usage until "), "{out}");
    }

    #[test]
    fn a_picked_model_is_never_swapped_and_goes_with_its_profile() {
        let mut bench = Bench::new();
        bench.index.workers.clear();
        bench.index.threads.clear();
        let [a, b] = [1, 2].map(|n| add_profile(&mut bench, n, &format!("p{n}")));
        let info = WorkerInfo {
            online: true,
            projects: ProjectsThere {
                has: [bench.project].into(),
                ..ProjectsThere::default()
            },
            agents: AgentsThere {
                profiles: [a, b].into(),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        let [atlas, lab] =
            ["atlas", "lab"].map(|name| add_computer(&mut bench, name, info.clone()));
        let project = bench.project;
        let at = |id| Where::Computer { id };
        let mut start = Start {
            on: Some(at(atlas)),
            profile: Some(a),
            ..Start::default()
        };
        let of = |start: &Start, bench: &Bench| start.choice(&bench.index, project).unwrap().model;
        assert_eq!(of(&start, &bench), agents::EVERY_DEVICE_TAKES);
        start.pick_model(chosen("early", None));
        assert_eq!(of(&start, &bench), "early", "nobody says what there is");

        let mut usual = model("Opus");
        usual.model.is_default = true;
        let early = agents::Offered {
            only_on: Some([lab].into()),
            ..model("Early")
        };
        let models = agents::ModelsOf {
            said_by: [atlas, lab].into(),
            all: vec![usual, early],
        };
        bench.index.models.insert(a, models);
        let isnt_there = Some("Early isn't on atlas yet.");
        let said = |start: &Start, bench: &Bench| notice(&bench.index, project, start);
        assert_eq!(of(&start, &bench), "early");
        assert_eq!(said(&start, &bench).as_deref(), isnt_there);
        start.pick_place(at(lab));
        assert_eq!(said(&start, &bench), None);
        start.pick_place(Where::Anywhere);
        assert_eq!(start.worker(&bench.index, project), Some(lab));
        assert_eq!(said(&start, &bench), None);
        bench.index.workers.get_mut(&lab).unwrap().online = false;
        assert_eq!(said(&start, &bench).as_deref(), isnt_there);

        assert_eq!(
            of(&start.for_project(&bench.index, project, None), &bench),
            "early"
        );
        start.pick_profile(a);
        assert_eq!(start.model, Some(chosen("early", None)));
        start.pick_profile(b);
        assert_eq!(start.model, None);
    }

    #[test]
    fn a_sign_in_thats_kept_on_devices_is_signed_out_there() {
        let (mut bench, mut last) = (Bench::new(), None);
        let work = add_profile(&mut bench, 1, "Work");
        let other = add_profile(&mut bench, 2, "Home");
        for (id, command) in [
            (1, "claude auth logout"),
            (2, "claude auth logout"),
            (3, "x"),
        ] {
            let sign_outs = [
                (work, command.to_owned()),
                (other, "claude auth logout".into()),
            ];
            let info = WorkerInfo {
                agents: AgentsThere {
                    sign_outs: sign_outs.into(),
                    ..AgentsThere::default()
                },
                ..WorkerInfo::default()
            };
            let id = DeviceId::made_at(id);
            bench.index.workers.insert(id, info);
            last = Some(id);
        }
        let where_ = |names: &str, command: &str| (names.to_owned(), command.to_owned());
        assert_eq!(
            sign_outs(&bench.index, work),
            [
                where_("A device and A device", "claude auth logout"),
                where_("A device", "x")
            ]
        );
        assert_eq!(sign_outs(&bench.index, ProfileId::made_at(3)), []);
        let there = sign_outs_on(&bench.index, last.unwrap());
        assert_eq!(
            there,
            [where_("Home", "claude auth logout"), where_("Work", "x")]
        );
    }

    #[test]
    fn an_agent_is_there_coming_or_not_used() {
        let info = |agents: &[&str], installing: Option<&[&str]>| {
            let own = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
            WorkerInfo {
                online: true,
                agents: AgentsThere {
                    installed: own(agents),
                    installing: installing.map(own),
                    ..AgentsThere::default()
                },
                ..WorkerInfo::default()
            }
        };
        let of = |info: &WorkerInfo| {
            [Harness::ClaudeCode, Harness::Codex].map(|harness| state(info).presence(harness))
        };
        let only_claude = info(&["Claude Code"], Some(&[]));
        assert_eq!(of(&only_claude), [Presence::Here, Presence::Absent]);
        assert!(state(&only_claude).has_its_agents);
        let adding = info(&["Claude Code"], Some(&["Codex"]));
        assert_eq!(of(&adding), [Presence::Here, Presence::Coming]);
        assert!(!state(&adding).has_its_agents);
        let failing = with_a_failure(Harness::Codex, "git is missing");
        assert_eq!(of(&failing), [Presence::Absent, Presence::Failed]);
        assert_eq!(of(&info(&[], None)), [Presence::Unknown, Presence::Unknown]);
        assert!(!state(&info(&[], None)).has_its_agents);
        assert!(state(&info(&["Claude Code", "Codex"], None)).has_its_agents);
    }
}
