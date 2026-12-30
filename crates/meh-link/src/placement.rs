use crate::{
    api::{
        ConnectorUse, Index, StartThread, WorkerInfo,
        agents::{self, EVERY_DEVICE_TAKES, Has, Presence, has},
        devices::DeviceIs,
        extensions::{DeviceScope, ExtensionThere, TagMatch},
        worker_rpc::ProjectBeside,
    },
    habitat::{self, HabitatKind, HabitatRequirement, SandboxAvailability},
    hardware::{self, Hardware},
    pairing::DeviceKind,
    rpc::{RpcError, RpcErrorKind},
    shared::{Connector, Device, Project, State, Where, shares},
    system_load::{ResourcePressure, SystemLoad, usual_turns},
};
use meh_proto::{
    compat_serde::those_known,
    extension::{Works, is_from_an_extension, name_of, ready_tag, tags_which},
    id::{ChatId, ConnectorId, DeviceId, KeyId, ProfileId, ProjectId, SpaceId},
    profile::{Account, Harness},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub const NOT_IN_A_PROJECT: &str = "that thread isn't in a project";
pub const SAY_WHICH_PROJECT: &str = "a space has no code of its own, so say which project";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementErrorKind {
    NoModel,
    Offline,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementError {
    pub why: PlacementErrorKind,
    pub words: String,
}

impl fmt::Display for PlacementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl PlacementError {
    pub fn may_be_later(&self) -> bool {
        self.why == PlacementErrorKind::Offline
    }
}

impl From<String> for PlacementError {
    fn from(words: String) -> Self {
        let why = PlacementErrorKind::Other;
        Self { why, words }
    }
}

impl From<PlacementError> for RpcError {
    fn from(PlacementError { why, words }: PlacementError) -> Self {
        let kind = match why {
            PlacementErrorKind::NoModel => RpcErrorKind::NoModel,
            PlacementErrorKind::Offline => RpcErrorKind::Unreachable,
            PlacementErrorKind::Other => RpcErrorKind::Other,
        };
        Self::new(kind, words)
    }
}

pub fn tag(text: &str) -> Result<String, String> {
    const LONGEST: usize = 24;
    let tag = text.trim().trim_start_matches('#').to_lowercase();
    let fits = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    if tag.is_empty() {
        return Err("Type a tag, such as work or big.".to_owned());
    }
    if tag.contains(char::is_whitespace) {
        return Err("A tag is one word.".to_owned());
    }
    if !tag.chars().all(fits) {
        return Err("A tag can have letters, numbers, dashes and dots.".to_owned());
    }
    if tag.chars().count() > LONGEST {
        return Err(format!("A tag can have {LONGEST} letters at most."));
    }
    if tag == "anywhere" {
        return Err("Every device counts as anywhere already.".to_owned());
    }
    Ok(tag)
}

pub fn is_chosen(index: &Index, extension: &str, id: DeviceId) -> bool {
    is_chosen_as(&index.state, index.workers.get(&id), extension, id)
}

fn is_chosen_as(state: &State, own: Option<&WorkerInfo>, extension: &str, id: DeviceId) -> bool {
    chosen_as(state, own, state.runs_on(extension), id) == TagMatch::Yes
}

fn chosen_as(
    state: &State,
    own: Option<&WorkerInfo>,
    runs_on: &DeviceScope,
    id: DeviceId,
) -> TagMatch {
    runs_on.chosen(id, |tag| has_tag(state, own, tag, id))
}

fn has_tag(state: &State, own: Option<&WorkerInfo>, tag: &str, id: DeviceId) -> TagMatch {
    let given = state.devices.get(&id);
    if given.is_some_and(|its| its.tags.contains(tag)) {
        return TagMatch::Yes;
    }
    match own {
        _ if is_from_an_extension(tag) => TagMatch::No,
        None => TagMatch::NotYet,
        Some(own) if own.tags.contains(tag) => TagMatch::Yes,
        Some(own) if may_get_tag(own, tag) => TagMatch::NotYet,
        Some(_) => TagMatch::No,
    }
}

pub fn would_be_chosen(index: &Index, runs_on: &DeviceScope, id: DeviceId) -> bool {
    chosen_as(&index.state, index.workers.get(&id), runs_on, id) == TagMatch::Yes
}

pub fn is_picked(index: &Index, extension: &str, id: DeviceId) -> bool {
    let own = index.workers.get(&id);
    let runs_on = index.state.runs_on(extension);
    runs_on.is_picked(id, |tag| has_tag(&index.state, own, tag, id))
}

pub fn turn_device(index: &Index, runs_on: &mut DeviceScope, id: DeviceId, on: bool) {
    let own = index.workers.get(&id);
    runs_on.turn_device(id, on, |tag| has_tag(&index.state, own, tag, id));
}

pub fn why_off(index: &Index, on: Option<DeviceId>, profile: ProfileId) -> Option<String> {
    if let Some(off) = index.state.whats_off(profile) {
        return Some(off.to_string());
    }
    why_agent_is_off(index, on, index.state.profiles.get(&profile)?.harness)
}

pub fn why_agent_is_off(index: &Index, on: Option<DeviceId>, agent: Harness) -> Option<String> {
    if index.state.agent_is_off(agent) {
        return Some(format!("{} was removed", agent.name()));
    }
    let id = on.filter(|id| !is_chosen(index, agent.slug(), *id))?;
    Some(is_off_on(agent, &index.state.device_name(id)))
}

pub fn runs_agent(index: &Index, id: DeviceId, agent: Harness) -> bool {
    why_agent_is_off(index, Some(id), agent).is_none()
}

pub fn should_have(index: &Index, id: DeviceId, agent: Harness) -> bool {
    let device = index.state.devices.get(&id);
    device.is_some_and(|its| its.takes_threads())
        && index.state.wants_agent(agent)
        && runs_agent(index, id, agent)
}

fn is_off_on(agent: Harness, place: &str) -> String {
    format!("{} is off on {place}", agent.name())
}

pub fn is_chosen_by_what_it_says(index: &Index, id: DeviceId) -> bool {
    let state = &index.state;
    let mut all = state.extension_ids().map(|its| state.runs_on(its));
    all.any(|runs_on| chosen_as(state, None, runs_on, id) == TagMatch::NotYet)
}

pub fn forget_where_its_not_chosen(state: &State, id: DeviceId, info: &mut WorkerInfo) {
    let all = state.extension_ids();
    let all = all.filter(|its| !is_chosen_as(state, Some(info), its, id));
    for extension in all.cloned().collect::<Vec<_>>() {
        let its = info.extensions.checked.as_mut();
        if let Some(there) = its.and_then(|all| all.get_mut(&extension)) {
            *there = ExtensionThere {
                installation: there.installation.take(),
                ..ExtensionThere::default()
            };
        }
    }
}

pub fn not_chosen(index: &Index, id: DeviceId) -> BTreeSet<String> {
    let all = index.state.extension_ids();
    let its = all.filter(|extension| !is_chosen(index, extension, id));
    its.cloned().collect()
}

pub fn checked(
    index: &Index,
    device: DeviceId,
) -> impl Iterator<Item = (&String, &ExtensionThere)> {
    let info = index.workers.get(&device);
    let all = info.and_then(|info| info.extensions.checked.as_ref());
    all.into_iter().flatten().filter(move |(id, its)| {
        index.state.has_on(id)
            && is_chosen(index, id, device)
            && index.state.installation(id) == its.installation
    })
}

pub(crate) fn own_tags(index: &Index, id: DeviceId) -> BTreeSet<String> {
    let Some(info) = index.workers.get(&id) else {
        return BTreeSet::new();
    };
    let own = info.tags.iter().filter(|tag| !is_from_an_extension(tag));
    let ready = checked(index, id).filter(|(_, its)| its.works.is_ready());
    let ready = ready.map(|(id, _)| ready_tag(id));
    own.cloned().chain(ready).collect()
}

fn lacks(index: &Index, id: DeviceId) -> BTreeMap<String, String> {
    let its = checked(index, id);
    its.filter_map(|(id, its)| match &its.works {
        Works::Missing { what, .. } => Some((name_of(id).to_owned(), what.clone())),
        _ => None,
    })
    .collect()
}

pub(crate) fn tags(index: &Index, id: DeviceId) -> BTreeSet<String> {
    let own = own_tags(index, id);
    let yours = index
        .state
        .devices
        .get(&id)
        .map(|device| device.tags.clone());
    own.into_iter().chain(yours.unwrap_or_default()).collect()
}

pub fn may_run(device: &Device, project: &Project) -> Result<(), String> {
    may_run_in(device, &project.group)
}

pub fn may_run_in(device: &Device, its_group: &Option<String>) -> Result<(), String> {
    match &device.group {
        _ if device.suspended.is_some() => Err(format!("{} is blocked", device.name)),
        _ if device.no_threads => Err(format!("{} doesn't run threads", device.name)),
        _ if device.is_outdated() => Err(device.has_to_update()),
        Some(group) if !shares(its_group, &device.group) => {
            Err(format!("{} is only for {group} projects", device.name))
        }
        _ => Ok(()),
    }
}

pub fn was_removed(target: ThreadTarget) -> &'static str {
    match target {
        ThreadTarget::Project(_) => "That project was removed",
        ThreadTarget::Space(_) => "That space was deleted",
        ThreadTarget::Chat(_) => "That chat was removed",
    }
}

pub fn runs(index: &Index, id: DeviceId, target: impl Into<ThreadTarget>) -> Result<(), String> {
    let (state, target) = (&index.state, target.into());
    let device = state.devices.get(&id).ok_or("That device was removed")?;
    let group = state.group_of(target).ok_or(was_removed(target))?;
    may_run_in(device, group)
}

pub fn runs_space(index: &Index, id: DeviceId, space: SpaceId) -> Result<(), String> {
    let device = index.state.devices.get(&id);
    let its = index.spaces.get(&space).ok_or("That space was deleted")?;
    may_run_in(device.ok_or("That device was removed")?, &its.group)
}

pub fn could_use(state: &State, id: DeviceId, profile: ProfileId) -> bool {
    let profile = state.profiles.get(&profile);
    profile.is_some_and(|profile| could_use_one_in(state, id, &profile.group))
}

pub fn could_run(index: &Index, id: DeviceId, profile: ProfileId) -> bool {
    could_use(&index.state, id, profile) && why_off(index, Some(id), profile).is_none()
}

pub fn could_use_one_in(state: &State, id: DeviceId, group: &Option<String>) -> bool {
    let device = state.devices.get(&id);
    device.is_some_and(|device| {
        device.may_have_keys() && (device.group.is_none() || shares(&device.group, group))
    })
}

pub fn can_have(
    index: &Index,
    id: DeviceId,
    target: impl Into<ThreadTarget>,
) -> Result<(), String> {
    match target.into() {
        ThreadTarget::Project(project) => can_have_project(index, id, project),
        ThreadTarget::Chat(chat) => can_have_chat(index, id, chat),
        ThreadTarget::Space(_) => Err(SAY_WHICH_PROJECT.to_owned()),
    }
}

fn can_have_chat(index: &Index, id: DeviceId, chat: ChatId) -> Result<(), String> {
    if !index.state.chats.contains_key(&chat) {
        return Err(was_removed(chat.into()).to_owned());
    }
    let info = index.workers.get(&id);
    match info.is_some_and(|info| info.takes_chat(chat)) {
        true => Ok(()),
        false => {
            let device = index.state.devices.get(&id);
            let device = device.map_or("that device", |device| &device.name);
            Err(format!("{device} has to update before it can have chats"))
        }
    }
}

fn can_have_project(index: &Index, id: DeviceId, project: ProjectId) -> Result<(), String> {
    let shared = index
        .state
        .projects
        .get(&project)
        .ok_or("That project was removed")?;
    let has = index
        .workers
        .get(&id)
        .is_some_and(|info| info.projects.has.contains(&project));
    if has || shared.remote.is_some() || shared.is_for_chats {
        return Ok(());
    }
    let device = index
        .state
        .devices
        .get(&id)
        .map_or("that device", |device| &device.name);
    Err(format!(
        "{} isn't on {device}, and has no remote to clone it from",
        shared.name
    ))
}

pub fn can_start(
    index: &Index,
    id: DeviceId,
    target: impl Into<ThreadTarget>,
) -> Result<(), String> {
    let target = target.into();
    let kind = index.state.effective_habitat(target, id);
    can_have(index, id, target)?;
    habitat::validate_device_habitat(index, kind, id)
}

pub fn gets_connector(index: &Index, id: DeviceId, connector: ConnectorId) -> bool {
    connectors_of(index, id).contains(&connector)
}

pub fn could_get_connector(device: &Device, connector: &Connector) -> bool {
    connector.used_in.reaches(device.group.as_ref())
        && device.may_have_keys()
        && !device.is_outdated()
}

pub fn may_try_connector(index: &Index, id: DeviceId, connector: ConnectorId) -> bool {
    let its = index.state.connectors.get(&connector);
    let its_project = its.and_then(|its| its.used_in.only_for());
    let has_it = |project: ProjectId| {
        let info = index.workers.get(&id);
        info.is_some_and(|info| info.projects.has.contains(&project))
    };
    its_project.is_none_or(has_it) && gets_connector(index, id, connector)
}

pub fn connectors_of(index: &Index, id: DeviceId) -> BTreeSet<ConnectorId> {
    let state = &index.state;
    let projects = state.projects.iter();
    let projects = projects.map(|(id, its)| (ThreadTarget::from(*id), &its.connectors));
    let chats = state.chats.iter();
    let chats = chats.map(|(id, its)| (ThreadTarget::from(*id), &its.connectors));
    let its = projects.chain(chats).filter(|(target, connectors)| {
        !connectors.is_empty()
            && runs(index, id, *target).is_ok()
            && can_have(index, id, *target).is_ok()
    });
    let its = its.flat_map(|(_, connectors)| connectors.iter().copied());
    let spaces = spaces_on(index, id);
    let theirs = spaces.flat_map(|space| index.state.connectors_for(space.into()));
    its.chain(theirs).collect()
}

fn spaces_on(index: &Index, id: DeviceId) -> impl Iterator<Item = SpaceId> {
    let all = index.spaces.iter();
    let may_have_them = move |group| could_use_one_in(&index.state, id, group);
    all.filter(move |(_, its)| {
        its.owner_device_id == id && !its.unavailable && may_have_them(&its.group)
    })
    .map(|(space, _)| *space)
}

pub fn looked_at_its_tools(
    index: &Index,
    connector: ConnectorId,
) -> Vec<(DeviceId, &ConnectorUse)> {
    looked_at_the_tools(index, connector, |worker| {
        gets_connector(index, worker, connector)
    })
}

pub fn looked_at_the_tools(
    index: &Index,
    connector: ConnectorId,
    gets_it: impl Fn(DeviceId) -> bool,
) -> Vec<(DeviceId, &ConnectorUse)> {
    let Some(its) = index.state.connectors.get(&connector) else {
        return vec![];
    };
    let server = its.server.mark();
    let uses = index.workers.iter().filter_map(|(worker, info)| {
        let its = info.connectors.used.get(&connector)?;
        (its.looked_ms > 0 && its.server == server).then_some((*worker, its))
    });
    let (get_it, others): (Vec<_>, Vec<_>) = uses.partition(|(worker, _)| gets_it(*worker));
    let mut looked = if get_it.is_empty() { others } else { get_it };
    looked.sort_by_key(|(worker, its)| (Reverse(its.looked_ms), *worker));
    looked
}

fn fits(index: &Index, on: &Where, id: DeviceId) -> bool {
    match on {
        Where::Anywhere => true,
        Where::Tag { tag } => tags(index, id).contains(tag),
        Where::Computer { id: wanted } => *wanted == id,
    }
}

fn may_get_tag(info: &WorkerInfo, tag: &str) -> bool {
    let hardware = info.hardware.as_ref();
    tag == hardware::TAG && hardware.is_some_and(|hardware| hardware.still_looking)
}

fn may_fit_soon(index: &Index, on: &Where, id: DeviceId) -> bool {
    let info = index.workers.get(&id);
    matches!(on, Where::Tag { tag } if info.is_some_and(|info| may_get_tag(info, tag)))
}

fn may_run_agent_soon(index: &Index, id: DeviceId, agent: Harness) -> bool {
    let state = &index.state;
    let own = index.workers.get(&id);
    let chosen = chosen_as(state, own, state.runs_on(agent.slug()), id);
    chosen == TagMatch::NotYet && !state.agent_is_off(agent)
}

pub fn waits_for_its_gpu(index: &Index, start: &StartThread, id: DeviceId) -> bool {
    let profile = index.state.profiles.get(&start.profile);
    may_fit_soon(index, &start.on, id)
        || profile.is_some_and(|its| may_run_agent_soon(index, id, its.harness))
}

fn why_none_takes_any(index: &Index, on: &Where) -> Option<String> {
    let mut there = index.workers.keys().filter(|id| fits(index, on, **id));
    there.find_map(|id| {
        let device = index.state.devices.get(id)?;
        device.is_outdated().then(|| device.has_to_update())
    })
}

pub fn matching(index: &Index, on: &Where) -> Vec<DeviceId> {
    matching_as(index, on, Counts::WhatIs)
}

fn matching_as(index: &Index, on: &Where, counts: Counts) -> Vec<DeviceId> {
    let may_come = |id| counts == Counts::WhatMayCome && may_fit_soon(index, on, id);
    index
        .workers
        .keys()
        .copied()
        .filter(|id| match index.state.devices.get(id) {
            Some(device) => {
                (fits(index, on, *id) || may_come(*id))
                    && (device.takes_threads() || matches!(on, Where::Computer { .. }))
            }
            None => false,
        })
        .collect()
}

pub fn wanted_by(tag: &str, state: &State) -> Option<String> {
    let name = tags_which(tag)?;
    let mut ids = state.extension_ids();
    ids.find(|id| name_of(id) == name).cloned()
}

fn why_none_has(index: &Index, tag: &str) -> String {
    let on = Where::Tag {
        tag: tag.to_owned(),
    };
    let mut ids = index.workers.keys();
    if let Some(id) = ids.find(|id| may_fit_soon(index, &on, **id)) {
        let device = index.state.device_name(*id);
        return format!("{device} is still looking for its GPU");
    }
    let nothing = format!("No device is tagged {tag}");
    let Some(extension) = tags_which(tag) else {
        return nothing;
    };
    let why = index.workers.keys().filter_map(|id| {
        let what = lacks(index, *id).remove(extension)?;
        Some(format!("{} needs {what}", index.state.device_name(*id)))
    });
    let why: Vec<_> = why.collect();
    match why.is_empty() {
        true => nothing,
        false => format!("{nothing}: {}", why.join(", ")),
    }
}

fn kind_of(on: &Where, article: &str) -> String {
    match on {
        Where::Tag { tag } => format!("{article} {tag} device"),
        _ => format!("{article} device"),
    }
}

pub fn may(
    index: &Index,
    target: impl Into<ThreadTarget>,
    on: &Where,
) -> Result<Vec<DeviceId>, String> {
    may_as(index, target.into(), on, Counts::WhatIs)
}

fn may_as(
    index: &Index,
    target: ThreadTarget,
    on: &Where,
    counts: Counts,
) -> Result<Vec<DeviceId>, String> {
    if !index.state.has_target(target) {
        return Err(was_removed(target).to_owned());
    }
    let all = matching_as(index, on, counts);
    if all.is_empty() {
        let why = why_none_takes_any(index, on);
        return Err(why.unwrap_or_else(|| match on {
            Where::Tag { tag } => why_none_has(index, tag),
            Where::Computer { .. } => "That device was removed".to_owned(),
            Where::Anywhere => "No device is connected".to_owned(),
        }));
    }
    let (may, refusals): (Vec<_>, Vec<_>) = all
        .into_iter()
        .map(|id| runs(index, id, target).map(|()| id))
        .partition(Result::is_ok);
    if may.is_empty() {
        let mut refusals = refusals.into_iter().filter_map(Result::err);
        return Err(match (on, refusals.next()) {
            (Where::Computer { .. }, Some(why)) => why,
            _ => format!("{} is for another group's projects", kind_of(on, "Every")),
        });
    }
    Ok(may.into_iter().flatten().collect())
}

pub fn has_checkout(info: &WorkerInfo, target: ThreadTarget) -> bool {
    match target {
        ThreadTarget::Project(id) => info.projects.has.contains(&id),
        ThreadTarget::Chat(id) => info.takes_chat(id),
        ThreadTarget::Space(_) => false,
    }
}

pub fn sign_in_at(index: &Index, target: impl Into<ThreadTarget>, on: &Where) -> Option<DeviceId> {
    let target = target.into();
    let may = may(index, target, on).ok()?;
    let online = may.into_iter().filter(|id| index.workers[id].online);
    online.min_by_key(|id| {
        let has_checkout = has_checkout(&index.workers[id], target);
        (
            resource_pressure(index, *id),
            !has_checkout,
            index.state.devices[id].name.clone(),
        )
    })
}

pub fn allowed(state: &State, target: impl Into<ThreadTarget>) -> Vec<ProfileId> {
    let target = target.into();
    let all = state.profiles.keys().copied();
    let mut allowed: Vec<_> = all.filter(|id| allows(state, target, *id)).collect();
    allowed.sort_by_key(|id| state.pays_per_use(&state.profiles[id]));
    allowed
}

pub fn could_sign_in(index: &Index, id: DeviceId, profile: ProfileId) -> bool {
    let account = index.state.profiles.get(&profile).map(|its| &its.account);
    let info = index.workers.get(&id);
    account.is_some_and(Account::is_signed_in_on_each_device)
        && could_run(index, id, profile)
        && info.is_some_and(|info| info.online && info.agents.own_sign_ins.is_some())
}

pub fn gets_its_key(index: &Index, id: DeviceId, profile: ProfileId) -> bool {
    let its = index.state.profiles.get(&profile);
    let info = index.workers.get(&id);
    its.is_some_and(|its| index.state.wants_agent(its.harness))
        && info.is_some_and(|info| {
            let there = &info.agents;
            info.online
                && there.keys_lent.contains(&profile)
                && !there.profiles.contains(&profile)
                && !there.refused.contains(&profile)
        })
}

pub(crate) fn sign_in_wanted(index: &Index, id: DeviceId, info: &WorkerInfo) -> Option<ProfileId> {
    let takes_threads = index.state.devices.get(&id)?.takes_threads();
    let asked = info.agents.own_sign_ins.as_ref()?;
    let installed = &info.agents.installed;
    let is_sure = installed.iter().all(|agent| asked.contains_key(agent))
        && info.agents.installing.iter().flatten().next().is_none();
    let runs_sandboxes = index.state.uses_sandboxes_on(id)
        && info.habitats.sandboxes == Some(SandboxAvailability::Ready)
        && !info.habitats.signed_in_for_sandboxes.is_empty();
    let could_run_one = runs_sandboxes || !info.agents.profiles.is_empty();
    if !takes_threads || !is_sure || could_run_one {
        return None;
    }
    let profiles = index.state.profiles.iter();
    let could = profiles.filter(|(profile, its)| {
        !info.agents.is_missing(its.harness) && could_sign_in(index, id, **profile)
    });
    let first = could.min_by_key(|(profile, its)| {
        let is_there = installed
            .iter()
            .any(|agent| agent == its.harness.reported_as());
        (!is_there, **profile)
    });
    first.map(|(profile, _)| *profile)
}

pub fn pick(
    index: &Index,
    target: impl Into<ThreadTarget>,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
) -> Result<DeviceId, PlacementError> {
    pick_in(
        index,
        (target, HabitatRequirement::DEFAULT),
        profile,
        model,
        on,
    )
}

pub fn pick_in(
    index: &Index,
    placing: impl Into<PlacementRequest>,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
) -> Result<DeviceId, PlacementError> {
    choose(index, placing.into(), profile, model, on, |_| false)
}

pub fn pick_or_wait_for_a_sign_in(
    index: &Index,
    target: impl Into<ThreadTarget>,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
) -> Result<DeviceId, PlacementError> {
    pick_in_or_wait_for_a_sign_in(
        index,
        (target, HabitatRequirement::DEFAULT),
        profile,
        model,
        on,
    )
}

pub fn pick_in_or_wait_for_a_sign_in(
    index: &Index,
    placing: impl Into<PlacementRequest>,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
) -> Result<DeviceId, PlacementError> {
    let could = |id| could_sign_in(index, id, profile);
    choose(index, placing.into(), profile, model, on, could)
}

pub fn surely_lives_in(index: &Index, target: impl Into<ThreadTarget>, on: &Where) -> HabitatKind {
    let target = target.into();
    let its = |id| index.state.effective_habitat(target, id);
    if let Where::Computer { id } = on {
        return its(*id);
    }
    let all = may(index, target, on).unwrap_or_default();
    all.into_iter().map(its).min().unwrap_or_default()
}

pub fn shown_to_live_in(index: &Index, start: &StartThread) -> HabitatKind {
    let (target, on) = (start.target, &start.on);
    let model = Some(&*start.choice.model);
    match pick_or_wait_for_a_sign_in(index, target, start.profile, model, on) {
        Ok(device) => index.state.effective_habitat(target, device),
        Err(_) => surely_lives_in(index, target, on),
    }
}

pub fn takes_model(
    index: &Index,
    id: DeviceId,
    profile: ProfileId,
    model: &str,
) -> Result<(), PlacementError> {
    its_provider_has(index, profile, model)?;
    match has(index, id, profile, model) {
        Has::Yes | Has::Unknown => Ok(()),
        Has::No => {
            let device = index.state.devices.get(&id);
            let device = device.map_or("that device", |device| &device.name);
            Err(lacks_model(index, profile, model, device))
        }
    }
}

pub fn can_start_space(
    index: &Index,
    space: SpaceId,
    profile: ProfileId,
    model: &str,
) -> Result<(), PlacementError> {
    let state = &index.state;
    let its = index
        .spaces
        .get(&space)
        .ok_or_else(|| "That space was deleted".to_owned())?;
    let on = its.owner_device_id;
    let shared = state.profile(profile).map_err(str::to_owned)?;
    if let Some(why) = why_off(index, Some(on), profile) {
        return Err(why.into());
    }
    if let Some(group) = &shared.group
        && !shares(&its.group, &shared.group)
    {
        return Err(format!("{} is only for {group} projects", shared.name).into());
    }
    runs_space(index, on, space)?;
    let device = state.device_name(on);
    if !index
        .workers
        .get(&on)
        .is_some_and(WorkerInfo::takes_messages)
    {
        let words = format!("{device} is offline");
        let why = PlacementErrorKind::Offline;
        return Err(PlacementError { why, words });
    }
    if !habitat::is_signed_in_on(index, HabitatKind::Worktree, on, profile) {
        return Err(format!("{} isn't signed in on {device}", shared.name).into());
    }
    takes_model(index, on, profile, model)
}

pub fn needs_a_model(index: &Index, profile: ProfileId) -> Option<KeyId> {
    let key = index.state.profiles.get(&profile)?.account.provider_key()?;
    let its = index.models.get(&profile);
    its.is_none_or(|its| its.all.is_empty()).then_some(key)
}

fn its_provider_has(index: &Index, profile: ProfileId, model: &str) -> Result<(), PlacementError> {
    let its = index.state.profiles.get(&profile);
    let Some(its) = its.filter(|its| its.account.provider().is_some()) else {
        return Ok(());
    };
    let name = &its.name;
    let refused = |words| {
        let why = PlacementErrorKind::NoModel;
        Err(PlacementError { why, words })
    };
    if needs_a_model(index, profile).is_some() {
        return refused(format!("Turn on a model for {name} first"));
    }
    let is_any = model.is_empty() || model == EVERY_DEVICE_TAKES;
    let mut on = index
        .models
        .get(&profile)
        .into_iter()
        .flat_map(|on| &on.all);
    match is_any || on.any(|its| its.model.id == model) {
        true => Ok(()),
        false => refused(format!("{model} isn't on for {name}")),
    }
}

fn lacks_model(index: &Index, profile: ProfileId, model: &str, place: &str) -> PlacementError {
    let model = agents::name(index, profile, model);
    PlacementError {
        why: PlacementErrorKind::NoModel,
        words: format!("{model} isn't on {place} yet"),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PlacementRequest {
    pub target: ThreadTarget,
    pub habitat: HabitatRequirement,
    pub is_below_another_project: bool,
}

impl<T: Into<ThreadTarget>> From<(T, HabitatRequirement)> for PlacementRequest {
    fn from((target, habitat): (T, HabitatRequirement)) -> Self {
        Self {
            target: target.into(),
            habitat,
            is_below_another_project: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Counts {
    WhatIs,
    WhatMayCome,
}

fn choose(
    index: &Index,
    placing: PlacementRequest,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
    may_wait: impl Fn(DeviceId) -> bool,
) -> Result<DeviceId, PlacementError> {
    let among = |counts| choose_among(index, placing, profile, model, on, (&may_wait, counts));
    let refused = match among(Counts::WhatIs) {
        Err(why) if !why.may_be_later() => why,
        picked => return picked,
    };
    let could = among(Counts::WhatMayCome);
    Err(PlacementError {
        why: match could.map_or_else(|why| why.may_be_later(), |_| true) {
            true => PlacementErrorKind::Offline,
            false => refused.why,
        },
        ..refused
    })
}

fn choose_among(
    index: &Index,
    placing: PlacementRequest,
    profile: ProfileId,
    model: Option<&str>,
    on: &Where,
    (may_wait, counts): (&dyn Fn(DeviceId) -> bool, Counts),
) -> Result<DeviceId, PlacementError> {
    let PlacementRequest {
        target,
        habitat: wanted,
        is_below_another_project,
    } = placing;
    let shared = index.state.profile(profile).map_err(str::to_owned)?;
    if let Some(why) = why_off(index, None, profile) {
        return Err(why.into());
    }
    if let Some(group) = &shared.group
        && !allows(&index.state, target, profile)
    {
        return Err(format!("{} is only for {group} projects", shared.name).into());
    }
    its_provider_has(index, profile, model.unwrap_or_default())?;
    let kind = |id| wanted.resolve_for(&index.state, target, id);
    let is_later = |id: DeviceId| {
        counts == Counts::WhatMayCome
            && kind(id) == HabitatKind::Sandbox
            && index.workers[&id].is_checking_for_sandboxes()
    };
    let one = matches!(on, Where::Computer { .. });
    let name = |id: DeviceId| index.state.devices[&id].name.clone();
    let mut left = may_as(index, target, on, counts)?;
    let first = left[0];
    left.retain(|id| can_have(index, *id, target).is_ok());
    if left.is_empty() {
        let why = if one {
            can_have(index, first, target).unwrap_err()
        } else if target.is_chat() {
            format!(
                "{} has to update before it can have chats",
                kind_of(on, "Every")
            )
        } else {
            let project = index.state.target_name(target).unwrap_or_default();
            format!(
                "{project} isn't on {}, and has no remote to clone it from",
                kind_of(on, "any")
            )
        };
        return Err(why.into());
    }
    if is_below_another_project {
        let first = left[0];
        left.retain(|id| index.workers[id].threads.starts_in_others);
        if left.is_empty() {
            let who = match one {
                true => name(first),
                false => kind_of(on, "Every"),
            };
            let why = "has to update before a thread of another project can start one there";
            return Err(format!("{who} {why}").into());
        }
    }
    let could_be_in_one = |id| {
        habitat::validate_agent_habitat(&index.state, kind(id), shared.harness, &shared.account)?;
        habitat::validate_target_habitat(index, kind(id), target)
    };
    let first = left[0];
    left.retain(|id| {
        runs_agent(index, *id, shared.harness)
            || counts == Counts::WhatMayCome && may_run_agent_soon(index, *id, shared.harness)
    });
    if left.is_empty() {
        let place = if one {
            name(first)
        } else {
            kind_of(on, "every")
        };
        return Err(is_off_on(shared.harness, &place).into());
    }
    let first = left[0];
    left.retain(|id| could_be_in_one(*id).is_ok());
    if left.is_empty() {
        could_be_in_one(first)?;
    }
    let first = left[0];
    left.retain(|id| {
        habitat::validate_device_habitat(index, kind(*id), *id).is_ok() || is_later(*id)
    });
    if left.is_empty() {
        let why = habitat::validate_device_habitat(index, kind(first), first).err();
        let none = || format!("{} can run sandboxes yet", kind_of(on, "No"));
        return Err(why.filter(|_| one).unwrap_or_else(none).into());
    }
    let is_missing = |id: DeviceId| index.workers[&id].agents.is_missing(shared.harness);
    let first = left[0];
    left.retain(|id| !is_missing(*id));
    if left.is_empty() {
        let agent = shared.harness.name();
        let words = if one {
            let place = name(first);
            match index.workers[&first]
                .agents
                .missing_info(shared.harness)
                .and_then(|its| its.found_version.as_deref())
            {
                Some(version) => format!("{agent} on {place} is {version}, which is too old"),
                None => format!("{agent} isn't installed on {place}"),
            }
        } else {
            format!("{agent} isn't installed on {}", kind_of(on, "any"))
        };
        return Err(words.into());
    }
    let who = (profile, shared.harness, &shared.account);
    let signed_in = |id: &DeviceId| {
        habitat::is_signed_in(&index.state, &index.workers[id], kind(*id), who)
            || is_later(*id)
            || counts == Counts::WhatMayCome && gets_its_key(index, *id, profile)
    };
    let online = |id: &DeviceId| index.workers[id].takes_messages();
    if !left.iter().any(online) {
        let words = if one {
            format!("{} is offline", name(first))
        } else {
            format!("{} is online", kind_of(on, "No"))
        };
        let why = PlacementErrorKind::Offline;
        return Err(PlacementError { why, words });
    }
    let is_away = |id: &&DeviceId| !online(id) && signed_in(id);
    let away: Vec<_> = left.iter().filter(is_away).copied().collect();
    if left.iter().any(signed_in) {
        left.retain(|id| online(id) && signed_in(id));
    } else {
        let only_in_sandboxes = left.iter().all(|id| kind(*id) == HabitatKind::Sandbox);
        left.retain(|id| may_wait(*id));
        if left.is_empty() {
            let place = if one { name(first) } else { kind_of(on, "any") };
            let lacks = match only_in_sandboxes {
                true => "isn't signed in for sandboxes",
                false => "isn't signed in",
            };
            return Err(format!("{} {lacks} on {place}", shared.name).into());
        }
    }
    if let Some(model) = model {
        let ready = left.clone();
        let takes_it = |id: &DeviceId| takes_model(index, *id, profile, model).is_ok();
        left.retain(takes_it);
        if left.is_empty() && !ready.is_empty() {
            let place = match ready[..] {
                [only] => name(only),
                _ => format!("{} that's online", kind_of(on, "any")),
            };
            let lacks = lacks_model(index, profile, model, &place);
            let is_on_one_thats_away = away.iter().any(takes_it);
            return Err(PlacementError {
                why: match is_on_one_thats_away {
                    true => PlacementErrorKind::Offline,
                    false => lacks.why,
                },
                ..lacks
            });
        }
    }
    let best = left
        .into_iter()
        .min_by_key(|&id| worker_rank(index, id, target, shared.harness));
    best.ok_or_else(|| PlacementError {
        why: PlacementErrorKind::Offline,
        words: format!(
            "{} where {} is signed in is offline",
            kind_of(on, "Every"),
            shared.name
        ),
    })
}

fn resource_pressure(index: &Index, id: DeviceId) -> (bool, bool, bool) {
    let device = index.device(id);
    (
        device.is_short_of(ResourcePressure::Disk),
        device.is_short_of(ResourcePressure::Memory),
        device.is_short_of(ResourcePressure::Cpu),
    )
}

fn turn_limit(index: &Index, id: DeviceId) -> Option<u32> {
    let from_state = index
        .state
        .devices
        .get(&id)
        .and_then(|device| device.most_turns)
        .filter(|&most| most > 0);
    let from_load = index.loads.get(&id).and_then(|load| {
        if load.most_turns > 0 {
            Some(load.most_turns)
        } else if load.cores > 0 {
            Some(usual_turns(load.cores))
        } else {
            None
        }
    });
    let from_line = index
        .workers
        .get(&id)
        .and_then(|info| info.threads.line.as_ref())
        .map(|line| line.most)
        .filter(|&most| most > 0);
    from_state.or(from_load).or(from_line)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct WorkerRank {
    agent_failed: bool,
    restarting: bool,
    pressure: (bool, bool, bool),
    at_capacity: bool,
    needs_checkout: bool,
    needs_agent: bool,
    slot_usage_bps: u64,
    capacity: Reverse<u32>,
    name: String,
}

fn worker_rank(index: &Index, id: DeviceId, target: ThreadTarget, harness: Harness) -> WorkerRank {
    let info = &index.workers[&id];
    let agent = Presence::of(info, harness);
    let busy = index
        .threads
        .values()
        .filter(|listed| {
            listed.worker == id
                && (listed.status.is_in_a_turn() || listed.status.is_about_to_start())
        })
        .count();
    let limit = turn_limit(index, id);
    let has_line = info
        .threads
        .line
        .as_ref()
        .is_some_and(|line| !line.threads.is_empty());
    let at_capacity = has_line || limit.is_some_and(|most| busy >= most as usize);
    let denominator = u64::from(limit.unwrap_or_else(|| usual_turns(0)));
    let slot_usage_bps = (busy as u64).saturating_mul(10_000) / denominator;
    WorkerRank {
        agent_failed: agent == Presence::Failed,
        restarting: !info.online,
        pressure: resource_pressure(index, id),
        at_capacity,
        needs_checkout: !has_checkout(info, target),
        needs_agent: agent != Presence::Here,
        slot_usage_bps,
        capacity: Reverse(limit.unwrap_or(0)),
        name: index.state.devices[&id].name.clone(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    pub id: DeviceId,
    pub name: String,
    pub tags: BTreeSet<String>,
    pub online: bool,
    pub profiles: Vec<String>,
    #[serde(default)]
    pub to_sign_in: Vec<String>,
    pub running: usize,
    #[serde(default)]
    pub load: Option<SystemLoad>,
    #[serde(default, deserialize_with = "those_known")]
    pub short_of: Vec<ResourcePressure>,
    #[serde(default)]
    pub is_updating: bool,
    #[serde(default)]
    pub lacks: BTreeMap<String, String>,
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub in_wsl: bool,
    #[serde(default)]
    pub hardware: Option<Hardware>,
}

pub fn is_ready(
    index: &Index,
    target: impl Into<ThreadTarget>,
    device: DeviceId,
    profile: ProfileId,
) -> bool {
    let kind = index.state.effective_habitat(target, device);
    habitat::is_signed_in_on(index, kind, device, profile)
        && why_off(index, Some(device), profile).is_none()
}

pub fn computers(index: &Index, target: impl Into<ThreadTarget>) -> Vec<Computer> {
    let target = target.into();
    let mut all: Vec<_> = matching(index, &Where::Anywhere)
        .into_iter()
        .filter(|id| runs(index, *id, target).is_ok())
        .filter(|id| can_start(index, *id, target).is_ok())
        .map(|id| {
            let its = index.device(id);
            let name = |id: &ProfileId| index.state.name_for_agents(*id);
            let to_sign_in = allowed(&index.state, target).into_iter();
            let to_sign_in = to_sign_in
                .filter(|its| !is_ready(index, target, id, *its) && could_sign_in(index, id, *its));
            let ready = allowed(&index.state, target).into_iter();
            let ready = ready.filter(|its| is_ready(index, target, id, *its));
            let info = &index.workers[&id];
            let running = |l: &&crate::api::Listed| l.worker == id && l.status.is_running;
            Computer {
                id,
                name: index.state.devices[&id].name.clone(),
                tags: tags(index, id),
                online: its.is_online(),
                profiles: ready.filter_map(|its| name(&its)).collect(),
                to_sign_in: to_sign_in.filter_map(|its| name(&its)).collect(),
                running: index.threads.values().filter(running).count(),
                load: index.loads.get(&id).cloned(),
                short_of: its.short_of.clone(),
                is_updating: its.is == DeviceIs::Restarting,
                lacks: lacks(index, id),
                release: info.update.release.clone(),
                in_wsl: info.wsl.is_some(),
                hardware: info.hardware.clone(),
            }
        })
        .collect();
    all.sort_by_key(|computer| (!computer.online, computer.name.clone()));
    all
}

pub fn shares_a_group(
    state: &State,
    own: impl Into<ThreadTarget>,
    other: impl Into<ThreadTarget>,
) -> bool {
    let both = state.group_of(own).zip(state.group_of(other));
    both.is_some_and(|(own, other)| own == other)
}

pub fn may_reach(state: &State, own: ThreadTarget, other: ThreadTarget) -> bool {
    own == other || shares_a_group(state, own, other)
}

pub fn is_beside(
    state: &State,
    own: impl Into<ThreadTarget>,
    other: impl Into<ThreadTarget>,
) -> bool {
    let other = other.into();
    other.project().is_some() && shares_a_group(state, own, other)
}

pub fn may_start_below(
    state: &State,
    own: impl Into<ThreadTarget>,
    other: impl Into<ThreadTarget>,
) -> bool {
    let (own, other) = (own.into(), other.into());
    is_beside(state, own, other)
        || (own.space().is_some() && other.is_chat() && shares_a_group(state, own, other))
}

pub fn all_beside(state: &State, own: impl Into<ThreadTarget>) -> Vec<ProjectBeside> {
    let own = own.into();
    let its = state.projects.iter();
    let its = its.filter(|(id, _)| is_beside(state, own, **id));
    let beside = its.map(|(id, project)| ProjectBeside {
        id: *id,
        name: project.name.clone(),
        repository: project.repository(),
    });
    beside.collect()
}

pub fn projects_beside(
    index: &Index,
    device: DeviceId,
    own: impl Into<ThreadTarget>,
) -> Vec<ProjectBeside> {
    let own = own.into();
    let runs_on = |on, id| runs(index, on, id).is_ok() && can_start(index, on, id).is_ok();
    let runs_anywhere = |id| {
        let mut online = index.workers.iter().filter(|(_, info)| info.online);
        online.any(|(on, _)| runs_on(*on, id))
    };
    let mut beside = all_beside(&index.state, own);
    beside.retain(|its| match own {
        ThreadTarget::Project(own) => own == its.id || runs_on(device, its.id),
        ThreadTarget::Chat(_) => runs_on(device, its.id),
        ThreadTarget::Space(_) => runs_anywhere(its.id),
    });
    beside
}

pub fn profiles(
    index: &Index,
    target: impl Into<ThreadTarget>,
) -> BTreeMap<ProfileId, Vec<DeviceId>> {
    let target = target.into();
    let mut all: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for computer in computers(index, target) {
        let ready = allowed(&index.state, target).into_iter();
        for profile in ready.filter(|its| is_ready(index, target, computer.id, *its)) {
            all.entry(profile).or_default().push(computer.id);
        }
    }
    all
}

pub fn allows(state: &State, target: impl Into<ThreadTarget>, profile: ProfileId) -> bool {
    is_for(state, target, profile) && state.is_on(profile)
}

pub fn is_for(state: &State, target: impl Into<ThreadTarget>, profile: ProfileId) -> bool {
    let both = state.group_of(target).zip(state.profiles.get(&profile));
    both.is_some_and(|(group, profile)| shares(group, &profile.group))
}

pub fn suits(state: &State, target: impl Into<ThreadTarget>, profile: ProfileId) -> bool {
    match target.into() {
        ThreadTarget::Chat(id) => state.chat_of(profile) == Some(id) && state.is_on(profile),
        target @ (ThreadTarget::Project(_) | ThreadTarget::Space(_)) => {
            allows(state, target, profile)
        }
    }
}

pub fn groups(state: &State) -> BTreeSet<String> {
    let projects = state.projects.values().map(|it| &it.group);
    let profiles = state.profiles.values().map(|it| &it.group);
    let devices = state.devices.values().map(|it| &it.group);
    let spaces = state.spaces.values().map(|it| &it.group);
    let all = projects.chain(spaces).chain(profiles).chain(devices);
    let all = all.flatten();
    let connectors = state.connectors.values();
    let connectors = connectors.flat_map(|it| it.used_in.groups());
    all.chain(connectors).cloned().collect()
}

pub fn group(state: &State, typed: &str) -> Result<String, String> {
    const LONGEST: usize = 24;
    let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    if typed.is_empty() {
        return Err("Type a name, such as Work or Personal.".to_owned());
    }
    if typed.chars().count() > LONGEST {
        return Err(format!(
            "A group's name can have {LONGEST} letters at most."
        ));
    }
    let is_it = |group: &String| group.to_lowercase() == typed.to_lowercase();
    Ok(groups(state).into_iter().find(is_it).unwrap_or(typed))
}

pub fn named(state: &State, on: &str) -> Where {
    let on = on.trim();
    if on.eq_ignore_ascii_case("anywhere") {
        return Where::Anywhere;
    }
    let is = |device: &Device| {
        device.kind == DeviceKind::Computer && device.name.eq_ignore_ascii_case(on)
    };
    let computer = state
        .devices
        .iter()
        .find(|(id, device)| is(device) || id.to_string() == on);
    computer.map_or_else(
        || Where::Tag {
            tag: on.to_lowercase(),
        },
        |(id, _)| Where::Computer { id: *id },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{
            AgentFailure, Listed, OwnSignIn, SpaceSummary,
            agents::{ModelsOf, Offered},
            spaces,
        },
        keys::DeviceKey,
        shared::{ChatRoom, LegacyScope, McpServer, Profile, ProjectScope},
    };
    use meh_proto::extension::{API, Fix, InstalledExtension, Package};
    use meh_proto::{event::ModelChoice, id::ThreadId, profile::Model, thread::Summary};
    use meh_testing::PatchSummary as _;
    use serde_json::json;

    struct Bench {
        index: Index,
        project: ProjectId,
        next: u64,
    }

    impl Bench {
        fn new() -> Self {
            let project = ProjectId::made_at(1);
            let mut index = Index::default();
            let remote = Some("git@github.com:acme/api.git".to_owned());
            let shared = Project {
                name: "api".into(),
                remote,
                ..Project::default()
            };
            index.state.projects.insert(project, shared);
            Self {
                index,
                project,
                next: 1,
            }
        }

        fn computer(&mut self, name: &str, tags: &[&str]) -> DeviceId {
            self.next += 1;
            let id = DeviceId::made_at(self.next);
            let key = DeviceKey::generate().public();
            let tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
            let device = Device {
                tags,
                ..Device::new(name.into(), DeviceKind::Computer, key)
            };
            self.index.state.devices.insert(id, device);
            let info = WorkerInfo {
                online: true,
                tags: ["linux".to_owned()].into(),
                ..WorkerInfo::default()
            };
            self.index.workers.insert(id, info);
            id
        }

        fn profile(
            &mut self,
            name: &str,
            group: Option<&str>,
            signed_in: &[DeviceId],
        ) -> ProfileId {
            self.next += 1;
            let id = ProfileId::made_at(self.next);
            let (harness, account) = (Harness::Codex, Account::key("sk-1234"));
            let group = group.map(str::to_owned);
            let profile = Profile {
                name: name.into(),
                harness,
                account,
                group,
            };
            self.index.state.profiles.insert(id, profile);
            for computer in signed_in {
                self.info(*computer).agents.profiles.insert(id);
            }
            id
        }

        fn subscription(&mut self, group: Option<&str>) -> ProfileId {
            let id = self.profile("Claude", group, &[]);
            let its = self.index.state.profiles.get_mut(&id).unwrap();
            its.harness = Harness::ClaudeCode;
            its.account = Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            };
            id
        }

        fn project(&mut self) -> &mut Project {
            let projects = &mut self.index.state.projects;
            projects.get_mut(&self.project).unwrap()
        }

        fn device(&mut self, id: DeviceId) -> &mut Device {
            self.index.state.devices.get_mut(&id).unwrap()
        }

        fn group_of(&mut self, id: DeviceId, group: Option<&str>) {
            self.device(id).group = group.map(str::to_owned);
        }

        fn info(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn running(&mut self, worker: DeviceId, profile: ProfileId) {
            self.thread(worker, profile, |summary| summary.patch("running", true));
        }

        fn thread(&mut self, worker: DeviceId, profile: ProfileId, change: fn(&mut Summary)) {
            self.next += 1;
            let mut summary = meh_testing::thread_summary("t", profile, 1);
            change(&mut summary);
            let listed = Listed::new(worker, self.project, summary);
            self.index
                .threads
                .insert(ThreadId::made_at(self.next), listed);
        }

        fn pick(&self, profile: ProfileId, on: &str) -> Result<DeviceId, String> {
            let on = named(&self.index.state, on);
            let picked = pick(&self.index, self.project, profile, None, &on);
            picked.map_err(|refused| refused.words)
        }
    }

    fn refused(reason: &str) -> Result<DeviceId, String> {
        Err(reason.to_owned())
    }

    fn offered(id: &str, only_on: Option<DeviceId>) -> Offered {
        Offered {
            model: Model {
                id: id.into(),
                name: format!("{id} 5.5"),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
                is_default: false,
                is_older: false,
            },
            only_on: only_on.map(|its| [its].into()),
        }
    }

    #[test]
    fn a_thread_isnt_placed_where_its_model_isnt() {
        let mut bench = Bench::new();
        let profile = bench.subscription(None);
        let [idle, busy] = ["idle", "busy"].map(|name| {
            let id = bench.computer(name, &[]);
            bench.info(id).agents.profiles.insert(profile);
            id
        });
        bench.running(busy, profile);
        let gone = DeviceId::made_at(9);
        let models = ModelsOf {
            said_by: [idle, busy, gone].into(),
            all: vec![
                offered("Haiku", None),
                offered("Opus", Some(busy)),
                offered("Sonnet", Some(gone)),
            ],
        };
        bench.index.models.insert(profile, models);
        let on = |model, on: &Where| {
            let picked = pick(&bench.index, bench.project, profile, Some(model), on);
            let waiting =
                pick_or_wait_for_a_sign_in(&bench.index, bench.project, profile, Some(model), on);
            assert_eq!(picked, waiting);
            picked
        };
        assert_eq!(on("Haiku", &Where::Anywhere), Ok(idle));
        assert_eq!(on("Opus", &Where::Anywhere), Ok(busy));
        assert_eq!(on("an-alias", &Where::Anywhere), Ok(idle));
        let no_model = |words: &str| PlacementError {
            why: PlacementErrorKind::NoModel,
            words: words.into(),
        };
        let itself = Where::Computer { id: idle };
        let refused = on("Opus", &itself).unwrap_err();
        assert_eq!(refused, no_model("Opus 5.5 isn't on idle yet"));
        assert_eq!(RpcError::from(refused).kind, RpcErrorKind::NoModel);
        let refused = on("Sonnet", &Where::Anywhere).unwrap_err();
        assert_eq!(
            refused,
            no_model("Sonnet 5.5 isn't on any device that's online yet")
        );
        bench.index.workers.get_mut(&busy).unwrap().online = false;
        let anywhere = Where::Anywhere;
        let later = pick(
            &bench.index,
            bench.project,
            profile,
            Some("Opus"),
            &anywhere,
        );
        assert!(later.unwrap_err().may_be_later(), "once busy is back");
    }

    #[test]
    fn a_sandbox_needs_a_device_a_project_and_an_account_that_can_have_one() {
        let mut bench = Bench::new();
        let [near, far] = ["near", "far"].map(|name| bench.computer(name, &[]));
        let codex = bench.profile("OpenAI", None, &[near, far]);
        let claude = bench.subscription(None);
        for id in [near, far] {
            let agents = &mut bench.info(id).agents;
            agents.profiles.insert(claude);
            agents.own_sign_ins = Some(BTreeMap::new());
        }
        let can = |bench: &mut Bench, id| {
            bench.info(id).habitats.sandboxes = Some(SandboxAvailability::Ready);
        };
        bench.index.state.habitat = HabitatKind::Sandbox;
        let project = bench.project;
        let words = |words: &str| refused(words);
        assert_eq!(
            bench.pick(codex, "near"),
            words("near has to update to run sandboxes")
        );
        bench.info(far).habitats.sandboxes = Some(SandboxAvailability::Checking);
        let later = pick(&bench.index, project, codex, None, &Where::Anywhere);
        assert!(later.unwrap_err().may_be_later(), "once far has checked");
        bench.info(far).agents.profiles.remove(&codex);
        let later = pick(&bench.index, project, codex, None, &Where::Anywhere);
        assert!(later.unwrap_err().may_be_later(), "it just started");
        bench.info(far).agents.profiles.insert(codex);
        can(&mut bench, near);
        let models = ModelsOf {
            said_by: [near, far].into(),
            all: vec![offered("Opus", Some(far))],
        };
        bench.index.models.insert(codex, models);
        let wants = |bench: &Bench| {
            let on = Where::Anywhere;
            pick(&bench.index, project, codex, Some("Opus"), &on).unwrap_err()
        };
        assert!(wants(&bench).may_be_later(), "far has it, once it can");
        bench.info(far).agents.profiles.remove(&codex);
        assert!(wants(&bench).may_be_later(), "it just started too");
        bench.info(far).agents.profiles.insert(codex);
        bench.info(far).habitats.sandboxes = Some(SandboxAvailability::Unavailable("no".into()));
        assert!(!wants(&bench).may_be_later());
        bench.index.models.clear();
        bench.index.state.habitat = HabitatKind::Worktree;
        for id in [near, far] {
            bench.info(id).habitats.sandboxes = Some(SandboxAvailability::Checking);
            bench.info(id).agents.profiles.remove(&codex);
        }
        let on = Where::Anywhere;
        let signed_out = pick(&bench.index, project, codex, None, &on);
        assert!(
            !signed_out.unwrap_err().may_be_later(),
            "worktrees wait for no check"
        );
        for id in [near, far] {
            bench.info(id).agents.profiles.insert(codex);
        }
        bench.index.state.habitat = HabitatKind::Sandbox;
        bench.info(near).habitats.sandboxes = None;
        can(&mut bench, far);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(far));
        assert!(can_start(&bench.index, near, project).is_err());
        assert!(can_have(&bench.index, near, project).is_ok());

        assert_eq!(
            bench.pick(claude, "far"),
            words("Claude isn't signed in for sandboxes on far")
        );
        let far_is = Where::Computer { id: far };
        let waits = pick_or_wait_for_a_sign_in(&bench.index, project, claude, None, &far_is);
        assert_eq!(waits, Ok(far));
        let kept = &mut bench.info(far).habitats.signed_in_for_sandboxes;
        kept.insert(claude);
        assert_eq!(bench.pick(claude, "far"), Ok(far));

        bench.project().remote = Some("https://gitlab.com/acme/api.git".into());
        let why = bench.pick(codex, "far").unwrap_err();
        assert!(why.starts_with("api isn't on GitHub"), "{why}");
        bench.project().habitat = Some(HabitatKind::Worktree);
        assert_eq!(bench.pick(codex, "near"), Ok(near));
    }

    #[test]
    fn a_device_that_still_looks_for_its_gpu_may_get_a_thread_for_one_later() {
        let mut bench = Bench::new();
        let [near, far] = ["near", "far"].map(|name| bench.computer(name, &[]));
        let codex = bench.profile("OpenAI", None, &[near, far]);
        let looks = |bench: &mut Bench, still_looking| {
            bench.info(near).hardware = Some(Hardware {
                still_looking,
                ..Hardware::default()
            });
        };
        let picks = |bench: &Bench, tag: &str| {
            let on = Where::Tag { tag: tag.into() };
            pick(&bench.index, bench.project, codex, None, &on)
        };
        looks(&mut bench, true);
        let later = picks(&bench, "gpu").unwrap_err();
        assert!(later.may_be_later());
        assert_eq!(later.words, "near is still looking for its GPU");
        assert!(!picks(&bench, "big").unwrap_err().may_be_later());
        bench.device(far).tags.insert("gpu".into());
        assert_eq!(picks(&bench, "gpu"), Ok(far), "it needn't wait");
        bench.device(far).tags.clear();
        bench.info(near).agents.profiles.clear();
        assert!(!picks(&bench, "gpu").unwrap_err().may_be_later());
        bench.info(near).agents.profiles.insert(codex);
        let agent = Harness::Codex.slug().to_owned();
        let tag = hardware::TAG.to_owned();
        let runs_on = &mut bench.index.state.runs_on;
        runs_on.insert(agent.clone(), DeviceScope::tagged(tag));
        assert!(picks(&bench, "gpu").unwrap_err().may_be_later());
        let anywhere = pick(&bench.index, bench.project, codex, None, &Where::Anywhere);
        assert!(anywhere.unwrap_err().may_be_later(), "Codex waits for it");
        bench.index.state.runs_on.remove(&agent);
        looks(&mut bench, false);
        let refused = picks(&bench, "gpu").unwrap_err();
        assert!(!refused.may_be_later());
        assert_eq!(refused.words, "No device is tagged gpu");
    }

    #[test]
    fn each_device_a_thread_could_go_to_has_a_habitat_of_its_own() {
        let mut bench = Bench::new();
        let [mac, linux] = ["mac", "linux"].map(|name| bench.computer(name, &[]));
        let claude = bench.subscription(None);
        for id in [mac, linux] {
            bench.info(id).agents.profiles.insert(claude);
        }
        bench.index.state.habitat = HabitatKind::Sandbox;
        bench.device(mac).habitat = Some(HabitatKind::Worktree);
        bench.info(linux).habitats.sandboxes = Some(SandboxAvailability::Checking);
        assert_eq!(bench.pick(claude, "mac"), Ok(mac), "it needs no sandboxes");
        assert_eq!(bench.pick(claude, "anywhere"), Ok(mac));

        let there = &mut bench.info(linux).habitats;
        there.sandboxes = Some(SandboxAvailability::Ready);
        assert_eq!(
            bench.pick(claude, "linux"),
            refused("Claude isn't signed in for sandboxes on linux")
        );
        let there = &mut bench.info(linux).habitats;
        there.signed_in_for_sandboxes.insert(claude);
        let start = |on: Where| StartThread {
            id: ThreadId::made_at(1),
            on,
            target: bench.project.into(),
            profile: claude,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![],
            parent: None,
            sender: None,
            artifact: None,
            title: None,
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        };
        let [on_mac, on_linux] = [mac, linux].map(|id| start(Where::Computer { id }));
        let anywhere = start(Where::Anywhere);
        let shown = |bench: &Bench, start| shown_to_live_in(&bench.index, start);
        assert_eq!(shown(&bench, &on_mac), HabitatKind::Worktree);
        assert_eq!(shown(&bench, &on_linux), HabitatKind::Sandbox);
        assert_eq!(bench.pick(claude, "anywhere"), Ok(linux));
        assert_eq!(shown(&bench, &anywhere), HabitatKind::Sandbox);
        bench.running(linux, claude);
        assert_eq!(bench.pick(claude, "anywhere"), Ok(mac));
        assert_eq!(shown(&bench, &anywhere), HabitatKind::Worktree);

        let sandboxed = (
            bench.project,
            HabitatRequirement::Exactly(HabitatKind::Sandbox),
        );
        let anywhere = Where::Anywhere;
        let picked = pick_in(&bench.index, sandboxed, claude, None, &anywhere);
        assert_eq!(picked, Ok(linux), "the Mac can't run one");
        for id in [mac, linux] {
            bench.info(id).online = false;
        }
        let surely = |bench: &Bench| surely_lives_in(&bench.index, bench.project, &anywhere);
        assert_eq!(surely(&bench), HabitatKind::Worktree);
        bench.device(mac).habitat = None;
        assert_eq!(surely(&bench), HabitatKind::Sandbox);
    }

    #[test]
    fn a_computer_that_has_to_update_is_passed_over_and_keeps_its_keys() {
        let mut bench = Bench::new();
        let old = bench.computer("old", &["big"]);
        let profile = bench.profile("OpenAI", None, &[old]);
        let concerns = &mut bench.device(old).concerns;
        concerns.insert(crate::trust_alert::TrustAlert::Outdated, 1);
        assert!(could_use(&bench.index.state, old, profile));
        let big = Where::Tag { tag: "big".into() };
        let itself = Where::Computer { id: old };
        for on in [&Where::Anywhere, &big, &itself] {
            let refused = pick(&bench.index, bench.project, profile, None, on).unwrap_err();
            assert_eq!(refused.words, "old has to update first");
        }
        let new = bench.computer("new", &[]);
        bench.info(new).agents.profiles.insert(profile);
        let picked = pick(&bench.index, bench.project, profile, None, &Where::Anywhere);
        assert_eq!(picked, Ok(new));
    }

    #[test]
    fn a_computer_that_runs_no_threads_is_never_picked() {
        let mut bench = Bench::new();
        let (small, big) = (bench.computer("small", &[]), bench.computer("tall", &[]));
        let codex = bench.profile("Codex", None, &[small, big]);
        assert_eq!(bench.pick(codex, "small"), Ok(small));
        bench.device(small).no_threads = true;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(big));
        assert_eq!(
            bench.pick(codex, "small"),
            refused("small doesn't run threads")
        );
    }

    #[test]
    fn an_app_with_a_computers_name_isnt_taken_for_it() {
        let mut bench = Bench::new();
        let (app, worker) = (bench.computer("DESK", &[]), bench.computer("desk", &[]));
        bench.device(app).kind = DeviceKind::App;
        bench.index.workers.remove(&app);
        let codex = bench.profile("Codex", None, &[worker]);
        assert_eq!(bench.pick(codex, "desk"), Ok(worker));
        assert_eq!(bench.pick(codex, "DESK"), Ok(worker));
    }

    #[test]
    fn prefers_a_checkout_then_the_quietest() {
        let mut bench = Bench::new();
        let (a, b, c) = (
            bench.computer("a", &["work"]),
            bench.computer("b", &["work"]),
            bench.computer("c", &[]),
        );
        let codex = bench.profile("Codex", None, &[a, b, c]);
        assert_eq!(
            bench.pick(codex, "work"),
            Ok(a),
            "nothing tells them apart but the name"
        );
        bench.running(a, codex);
        assert_eq!(bench.pick(codex, "work"), Ok(b));
        let project = bench.project;
        bench.info(a).projects.has.insert(project);
        assert_eq!(
            bench.pick(codex, "Work"),
            Ok(a),
            "it's busier, but needs no clone"
        );
        assert_eq!(bench.pick(codex, "anywhere"), Ok(a));
        bench.info(a).online = false;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        assert_eq!(bench.pick(codex, "C"), Ok(c), "a device by its name");
        assert_eq!(bench.pick(codex, "a"), refused("a is offline"));
        bench.info(a).update.is_restarting = true;
        assert_eq!(bench.pick(codex, "a"), Ok(a), "it's back in a moment");
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b), "that one's here");
    }

    #[test]
    fn an_agent_is_picked_only_where_it_may_run_and_otherwise_you_hear_it_is_off() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &["work"]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        let agent = Harness::Codex.slug().to_owned();
        let runs_on = |bench: &mut Bench, devices: &[DeviceId]| {
            let only = DeviceScope::only(devices.iter().copied());
            bench.index.state.runs_on.insert(agent.clone(), only);
        };
        runs_on(&mut bench, &[b]);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        assert_eq!(bench.pick(codex, "a"), refused("Codex is off on a"));
        let none_there = refused("Codex is off on every work device");
        assert_eq!(bench.pick(codex, "work"), none_there);
        runs_on(&mut bench, &[]);
        let nowhere = refused("Codex is off on every device");
        assert_eq!(bench.pick(codex, "anywhere"), nowhere);

        let its = json!({"api": API, "agent": {"in_meh": Harness::Codex.slug(), "speaks": ["responses"]}});
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
        let state = &mut bench.index.state;
        state
            .extensions
            .insert(Harness::Codex.slug().to_owned(), kept);
        state
            .extensions_off
            .insert(Harness::Codex.slug().to_owned());
        assert_eq!(bench.pick(codex, "a"), refused("Codex was removed"));
    }

    fn has_codex(info: &mut WorkerInfo) {
        info.agents.installed = vec!["Codex".into()];
        (info.agents.installing, info.agents.failed_agents) = (Some(vec![]), Some(BTreeMap::new()));
    }

    fn installs_codex(info: &mut WorkerInfo) {
        info.agents.installed.clear();
        info.agents.installing = Some(vec!["Codex".into()]);
        info.agents.failed_agents = Some(BTreeMap::new());
    }

    fn cant_get_codex(info: &mut WorkerInfo) {
        installs_codex(info);
        let failure = AgentFailure {
            why: "couldn't reach registry.npmjs.org".into(),
            is_outdated: true,
            is_given: false,
        };
        info.agents.failed_agents = Some([("Codex".to_owned(), failure)].into());
    }

    #[test]
    fn a_device_whose_agent_cant_run_is_picked_only_when_no_other_could() {
        let mut bench = Bench::new();
        let (a, b) = (
            bench.computer("a", &["work"]),
            bench.computer("b", &["work"]),
        );
        let codex = bench.profile("Codex", None, &[a, b]);
        let project = bench.project;
        bench.info(a).projects.has.insert(project);
        bench.running(b, codex);
        cant_get_codex(bench.info(a));
        for gets_it in [has_codex, installs_codex] {
            gets_it(bench.info(b));
            assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
            assert_eq!(bench.pick(codex, "work"), Ok(b));
        }
        (bench.info(b).online, bench.info(b).update.is_restarting) = (false, true);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b), "it's back soon");
        assert_eq!(bench.pick(codex, "a"), Ok(a), "you asked for it");
        bench.info(b).update.is_restarting = false;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(a), "it keeps trying");
    }

    #[test]
    fn a_device_that_has_the_agent_goes_first_but_not_before_a_checkout() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        installs_codex(bench.info(a));
        has_codex(bench.info(b));
        bench.running(b, codex);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        let project = bench.project;
        bench.info(a).projects.has.insert(project);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "it's ready in a minute"
        );
        cant_get_codex(bench.info(a));
        bench.info(a).agents.installed = vec!["Codex".into()];
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "only an update failed"
        );
    }

    #[test]
    fn a_sign_in_isnt_asked_for_where_the_agent_cant_run() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.subscription(None);
        let profiles = &mut bench.index.state.profiles;
        profiles.get_mut(&codex).unwrap().harness = Harness::Codex;
        for id in [a, b] {
            bench.info(id).agents.own_sign_ins = Some(BTreeMap::new());
        }
        cant_get_codex(bench.info(a));
        let on = Where::Anywhere;
        let picked = pick_or_wait_for_a_sign_in(&bench.index, bench.project, codex, None, &on);
        assert_eq!(picked, Ok(b));
    }

    #[test]
    fn a_thread_about_to_start_makes_its_device_busier_but_doesnt_run_there_yet() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        bench.thread(a, codex, |summary| summary.patch("due", true));
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        bench.running(b, codex);
        bench.running(b, codex);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(a));
        let running = |computer: Computer| (computer.name, computer.running);
        let all = computers(&bench.index, bench.project).into_iter();
        let shown: BTreeMap<_, _> = all.map(running).collect();
        assert_eq!(shown, BTreeMap::from([("a".into(), 0), ("b".into(), 2)]));
    }

    fn healthy_load(cores: u32, most_turns: u32) -> SystemLoad {
        use crate::system_load::Capacity;
        const GB: u64 = 1_000_000_000;
        SystemLoad {
            cores,
            cpu_percent: 20,
            average: 1.0,
            memory: Capacity {
                left_bytes: 32 * GB,
                all_bytes: 64 * GB,
            },
            disk: Capacity {
                left_bytes: 200 * GB,
                all_bytes: 500 * GB,
            },
            most_turns,
        }
    }

    #[test]
    fn avoids_workers_under_resource_pressure_even_with_a_checkout() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        let project = bench.project;
        bench.info(a).projects.has.insert(project);
        bench.index.loads.insert(a, healthy_load(8, 8));
        bench.index.loads.insert(b, healthy_load(8, 8));
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "healthy checkout wins"
        );

        let high_cpu = SystemLoad {
            cpu_percent: 95,
            average: 16.0,
            ..healthy_load(8, 8)
        };
        let low_memory = SystemLoad {
            memory: crate::system_load::Capacity {
                left_bytes: 2_000_000_000,
                all_bytes: 64_000_000_000,
            },
            ..healthy_load(8, 8)
        };
        let low_disk = SystemLoad {
            disk: crate::system_load::Capacity {
                left_bytes: 5_000_000_000,
                all_bytes: 500_000_000_000,
            },
            ..healthy_load(8, 8)
        };

        bench.index.loads.insert(a, high_cpu.clone());
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b), "avoids high CPU");

        bench.index.loads.insert(a, low_memory.clone());
        bench.index.loads.insert(b, high_cpu);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "high CPU beats low memory"
        );

        bench.index.loads.insert(a, low_disk.clone());
        bench.index.loads.insert(b, low_memory);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "low memory beats low disk"
        );

        bench.index.loads.insert(b, low_disk);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "still picks when every worker is pressured"
        );
    }

    #[test]
    fn avoids_workers_at_turn_capacity_even_with_a_checkout() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        let project = bench.project;
        bench.info(a).projects.has.insert(project);
        bench.index.loads.insert(a, healthy_load(4, 2));
        bench.index.loads.insert(b, healthy_load(8, 8));

        bench.running(a, codex);
        for _ in 0..3 {
            bench.running(b, codex);
        }
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "still has a free slot and checkout"
        );

        bench.running(a, codex);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "full checkout loses to a worker with free slots"
        );

        for _ in 0..5 {
            bench.running(b, codex);
        }
        bench.running(a, codex);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "when both are full, checkout still wins"
        );

        bench.info(b).projects.has.insert(project);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "when both are full with checkouts, lower overload ratio wins (8/8 < 3/2)"
        );
    }

    #[test]
    fn respects_state_most_turns_and_queued_line_without_load_report() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        let project = bench.project;
        bench.info(a).projects.has.insert(project);

        bench.device(a).most_turns = Some(1);
        bench.running(a, codex);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "configured agent limit marks a full before load report"
        );

        bench.device(a).most_turns = None;
        bench.info(a).threads.line = Some(crate::api::Line {
            most: 1,
            threads: vec![ThreadId::made_at(99)],
        });
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "a non-empty worker queue marks a full"
        );
    }

    #[test]
    fn balances_by_turn_slot_utilization_and_capacity() {
        let mut bench = Bench::new();
        let (alpha, zeta) = (bench.computer("alpha", &[]), bench.computer("zeta", &[]));
        let codex = bench.profile("Codex", None, &[alpha, zeta]);
        let project = bench.project;
        bench.info(alpha).projects.has.insert(project);
        bench.info(zeta).projects.has.insert(project);
        bench.index.loads.insert(alpha, healthy_load(4, 4));
        bench.index.loads.insert(zeta, healthy_load(16, 16));

        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(zeta),
            "higher capacity breaks idle tie instead of device name"
        );
        bench.running(zeta, codex);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(alpha),
            "idle worker (0/4) beats 1/16"
        );
        bench.running(alpha, codex);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(zeta), "1/16 beats 1/4");
        bench.running(zeta, codex);
        bench.running(zeta, codex);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(zeta),
            "3/16 still beats 1/4"
        );
        bench.running(zeta, codex);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(zeta),
            "tied at 25% (4/16 vs 1/4), higher capacity wins"
        );
    }

    #[test]
    fn background_tasks_do_not_consume_turn_slots_for_placement() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        let project = bench.project;
        bench.info(a).projects.has.insert(project);
        bench.index.loads.insert(a, healthy_load(4, 2));
        bench.index.loads.insert(b, healthy_load(4, 2));

        for _ in 0..2 {
            bench.thread(a, codex, |summary| {
                summary.background.push(meh_proto::event::BackgroundTask {
                    id: "bg".into(),
                    subject: "dev server".into(),
                    since_ms: None,
                    is_left: false,
                    helper: None,
                });
            });
        }
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(a),
            "background tasks do not hold turn slots"
        );
    }

    #[test]
    fn uses_derived_device_pressure_cores_fallback_and_sign_in_ranking() {
        let mut bench = Bench::new();
        let (a, b) = (bench.computer("a", &[]), bench.computer("b", &[]));
        let codex = bench.profile("Codex", None, &[a, b]);
        let project = bench.project;
        bench.info(a).projects.has.insert(project);

        bench.index.loads.insert(a, healthy_load(4, 0));
        bench.index.loads.insert(b, healthy_load(8, 0));
        for _ in 0..4 {
            bench.running(a, codex);
        }
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "4 running fills usual_turns(4) = 4 even when most_turns is 0"
        );

        bench.index.threads.clear();
        bench.index.loads.clear();
        let mut states = crate::api::DerivedStates::of(&bench.index, 1);
        states
            .devices
            .get_mut(&a)
            .unwrap()
            .short_of
            .push(ResourcePressure::Disk);
        bench.index.states = Some(states);
        assert_eq!(
            bench.pick(codex, "anywhere"),
            Ok(b),
            "respects derived DeviceState.short_of"
        );
        assert_eq!(
            sign_in_at(&bench.index, project, &Where::Anywhere),
            Some(b),
            "sign_in_at also avoids pressured devices"
        );
    }

    #[test]
    fn says_why_nothing_fits() {
        let mut bench = Bench::new();
        let (atlas, gpu) = (
            bench.computer("atlas", &["build"]),
            bench.computer("gpu-01", &["gpu"]),
        );
        let codex = bench.profile("Codex", None, &[atlas]);
        let work = bench.profile("Work Claude", Some("Work"), &[atlas, gpu]);
        assert_eq!(
            bench.pick(codex, "gpu"),
            refused("Codex isn't signed in on any gpu device")
        );
        assert_eq!(
            bench.pick(codex, "gpu-01"),
            refused("Codex isn't signed in on gpu-01")
        );
        assert_eq!(
            bench.pick(work, "anywhere"),
            refused("Work Claude is only for Work projects")
        );
        assert_eq!(bench.pick(codex, "big"), refused("No device is tagged big"));
        bench.info(atlas).online = false;
        assert_eq!(
            bench.pick(codex, "build"),
            refused("No build device is online")
        );
        assert_eq!(
            bench.pick(codex, "linux"),
            refused("Every linux device where Codex is signed in is offline")
        );
        bench.project().remote = None;
        assert_eq!(
            bench.pick(codex, "anywhere"),
            refused("api isn't on any device, and has no remote to clone it from")
        );
    }

    #[test]
    fn a_group_is_only_for_its_projects_and_no_group_is_for_every_project() {
        let mut bench = Bench::new();
        let (laptop, home) = (
            bench.computer("laptop", &["fast"]),
            bench.computer("home", &[]),
        );
        let mine = bench.profile("Claude", None, &[laptop, home]);
        let work = bench.profile("Work Claude", Some("Work"), &[laptop, home]);
        let own = bench.profile("My Claude", Some("Personal"), &[laptop, home]);
        bench.group_of(laptop, Some("Work"));

        assert_eq!(bench.pick(mine, "anywhere"), Ok(home));
        assert_eq!(
            bench.pick(mine, "laptop"),
            refused("laptop is only for Work projects")
        );
        assert_eq!(
            bench.pick(mine, "fast"),
            refused("Every fast device is for another group's projects")
        );

        bench.project().group = Some("Work".into());
        assert_eq!(bench.pick(work, "laptop"), Ok(laptop));
        assert_eq!(bench.pick(mine, "home"), Ok(home), "no group fits all");
        assert_eq!(
            bench.pick(own, "home"),
            refused("My Claude is only for Personal projects")
        );
    }

    #[test]
    fn a_thread_waits_for_a_sign_in_only_where_that_can_happen() {
        let mut bench = Bench::new();
        let (mac, old) = (bench.computer("mac", &[]), bench.computer("old", &[]));
        bench.info(mac).agents.own_sign_ins = Some(BTreeMap::new());
        let claude = bench.subscription(None);
        let start = |bench: &Bench, id, on: &Where| {
            let picked = pick_or_wait_for_a_sign_in(&bench.index, bench.project, id, None, on);
            picked.map_err(|refused| refused.words)
        };
        let on = |id| Where::Computer { id };
        assert_eq!(start(&bench, claude, &on(mac)), Ok(mac));
        assert_eq!(start(&bench, claude, &Where::Anywhere), Ok(mac));
        assert_eq!(
            bench.pick(claude, "mac"),
            refused("Claude isn't signed in on mac")
        );
        let missing = refused("Claude isn't signed in on old");
        assert_eq!(
            start(&bench, claude, &on(old)),
            missing,
            "it would fail there"
        );
        let its = |bench: &Bench, id| {
            let all = computers(&bench.index, bench.project).into_iter();
            all.filter(|its| its.id == id).collect::<Vec<_>>().remove(0)
        };
        assert_eq!(its(&bench, mac).to_sign_in, ["Claude"]);
        assert!(its(&bench, old).to_sign_in.is_empty());

        let key = bench.profile("Key", None, &[]);
        let missing = refused("Key isn't signed in on mac");
        assert_eq!(start(&bench, key, &on(mac)), missing);
        bench.info(old).agents.profiles.insert(claude);
        assert_eq!(start(&bench, claude, &Where::Anywhere), Ok(old));
        bench.info(mac).online = false;
        let away = refused("mac is offline");
        assert_eq!(start(&bench, claude, &on(mac)), away);
    }

    #[test]
    fn a_thread_waits_for_a_key_only_where_its_agent_was_asked_for() {
        let mut bench = Bench::new();
        let mac = bench.computer("mac", &[]);
        let on = Where::Computer { id: mac };
        let key = bench.profile("Key", None, &[]);
        let start = |bench: &Bench| pick(&bench.index, bench.project, key, None, &on);
        let is_missing = |bench: &Bench| start(bench).unwrap_err();
        assert!(!is_missing(&bench).may_be_later());

        let codex = Harness::Codex.slug().to_owned();
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        let state = &mut bench.index.state;
        state.extensions.insert(codex.clone(), kept);
        state.agents_wanted.insert(codex);
        assert!(!is_missing(&bench).may_be_later(), "it never gets the key");
        bench.info(mac).agents.keys_lent.insert(key);
        assert!(is_missing(&bench).may_be_later(), "it's on its way");
        bench.info(mac).agents.refused.insert(key);
        assert!(!is_missing(&bench).may_be_later(), "it doesn't work");
        bench.info(mac).agents.refused.clear();
        bench.info(mac).agents.profiles.insert(key);
        assert_eq!(start(&bench), Ok(mac), "the device waits for its agent");
    }

    fn sign_ins_wanted(index: &Index) -> BTreeMap<DeviceId, ProfileId> {
        let all = index.workers.iter();
        all.filter_map(|(id, info)| Some((*id, sign_in_wanted(index, *id, info)?)))
            .collect()
    }

    #[test]
    fn a_sign_in_is_wanted_where_no_thread_could_run() {
        let mut bench = Bench::new();
        let mac = bench.computer("mac", &[]);
        bench.info(mac).agents.installed = vec!["Claude Code".into()];
        let codex = bench.profile("Codex", None, &[]);
        assert!(sign_ins_wanted(&bench.index).is_empty());
        let codex_plan = bench.subscription(None);
        bench
            .index
            .state
            .profiles
            .get_mut(&codex_plan)
            .unwrap()
            .harness = Harness::Codex;
        let claude = bench.subscription(None);
        assert!(sign_ins_wanted(&bench.index).is_empty(), "nobody looked");
        bench.info(mac).agents.own_sign_ins = Some(BTreeMap::new());
        assert!(sign_ins_wanted(&bench.index).is_empty(), "it couldn't ask");
        let nobody = [("Claude Code".to_owned(), OwnSignIn::Nobody)];
        bench.info(mac).agents.own_sign_ins = Some(nobody.into());
        let wanted = BTreeMap::from([(mac, claude)]);
        assert_eq!(sign_ins_wanted(&bench.index), wanted, "its agent is there");

        bench.info(mac).agents.profiles.insert(codex);
        assert!(sign_ins_wanted(&bench.index).is_empty(), "something runs");
        bench.info(mac).agents.profiles.clear();
        let habitats = &mut bench.info(mac).habitats;
        habitats.sandboxes = Some(SandboxAvailability::Ready);
        habitats.signed_in_for_sandboxes.insert(claude);
        assert_eq!(sign_ins_wanted(&bench.index), wanted, "nothing uses one");
        bench.index.state.habitat = HabitatKind::Sandbox;
        assert!(sign_ins_wanted(&bench.index).is_empty(), "a sandbox runs");
        bench.index.state.habitat = HabitatKind::Worktree;
        bench.device(mac).no_threads = true;
        assert!(sign_ins_wanted(&bench.index).is_empty(), "you said so");
        bench.device(mac).no_threads = false;
        bench.group_of(mac, Some("Work"));
        assert_eq!(sign_ins_wanted(&bench.index), wanted);
        bench.info(mac).online = false;
        assert!(sign_ins_wanted(&bench.index).is_empty());
    }

    #[test]
    fn a_device_is_lent_only_what_its_projects_could_use() {
        let mut bench = Bench::new();
        let laptop = bench.computer("laptop", &[]);
        let all = [None, Some("Work"), Some("Personal")];
        let all = all.map(|group| bench.profile("Claude", group, &[]));
        let lent = |bench: &Bench| all.map(|id| could_use(&bench.index.state, laptop, id));
        assert_eq!(lent(&bench), [true, true, true]);
        bench.group_of(laptop, Some("Work"));
        assert_eq!(lent(&bench), [true, true, false]);
        bench.device(laptop).no_threads = true;
        assert_eq!(lent(&bench), [false, false, false]);
    }

    #[test]
    fn agents_hear_only_what_could_run_their_project() {
        let mut bench = Bench::new();
        let (atlas, lab) = (
            bench.computer("atlas", &["build"]),
            bench.computer("lab-box", &[]),
        );
        bench.profile("Codex", None, &[atlas, lab]);
        let other = bench.profile("Private", Some("Personal"), &[atlas]);
        bench.group_of(lab, Some("Personal"));
        bench.running(atlas, other);
        let all = computers(&bench.index, bench.project);
        let names: Vec<_> = all.iter().map(|its| its.name.as_str()).collect();
        assert_eq!(names, ["atlas"], "the other one is for other projects");
        assert_eq!(
            all[0].profiles,
            ["Codex"],
            "another profile there isn't this project's business"
        );
        assert_eq!((all[0].running, all[0].tags.len()), (1, 2));
    }

    #[test]
    fn profiles_come_with_where_they_run_and_online_first() {
        let mut bench = Bench::new();
        let (atlas, lab) = (bench.computer("atlas", &[]), bench.computer("lab-box", &[]));
        let codex = bench.profile("Codex", None, &[atlas, lab]);
        bench.profile("Private", Some("Personal"), &[atlas]);
        bench.info(atlas).online = false;
        let all = profiles(&bench.index, bench.project);
        assert_eq!(all, [(codex, vec![lab, atlas])].into());
    }

    #[test]
    fn a_group_typed_again_is_the_one_you_have() {
        let mut bench = Bench::new();
        bench.project().group = Some("Work".into());
        let state = &bench.index.state;
        assert_eq!(group(state, " work "), Ok("Work".to_owned()));
        assert_eq!(group(state, "Side  jobs"), Ok("Side jobs".to_owned()));
        assert!(group(state, "  ").is_err());
        assert!(group(state, &"x".repeat(25)).is_err());
        assert_eq!(groups(state), ["Work".to_owned()].into());
    }

    #[test]
    fn tags_are_one_plain_word() {
        assert_eq!(tag(" #Work "), Ok("work".to_owned()));
        assert_eq!(tag("x86-64"), Ok("x86-64".to_owned()));
        for bad in ["", "two words", "a/b", "anywhere", &"x".repeat(30)] {
            assert!(tag(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_extensions_tag_comes_from_what_its_check_said() {
        let mut bench = Bench::new();
        let (mac, old) = (bench.computer("mac", &[]), bench.computer("old", &[]));
        let id = "own:phone";
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        bench.index.state.extensions.insert(id.to_owned(), kept);
        let ready = "phone:ready".to_owned();
        for device in [mac, old] {
            bench.info(device).tags.insert(ready.clone());
        }
        let on = Where::Tag { tag: ready };
        let says = |bench: &mut Bench, installation: Option<&str>, works| {
            let there = ExtensionThere {
                installation: installation.map(str::to_owned),
                works,
                ..ExtensionThere::default()
            };
            bench.info(mac).extensions.checked = Some([(id.to_owned(), there)].into());
            matching(&bench.index, &on)
        };
        let (what, fix) = ("Xcode".to_owned(), Fix::default());
        let missing = Works::Missing { what, fix };
        assert_eq!(says(&mut bench, None, missing.clone()), []);
        assert_eq!(says(&mut bench, None, Works::READY), [mac]);
        assert_eq!(says(&mut bench, Some("1-0"), Works::READY), []);
        assert!(says(&mut bench, None, missing).is_empty());
        let why = why_none_has(&bench.index, "phone:ready");
        assert_eq!(why, "No device is tagged phone:ready: mac needs Xcode");
        says(&mut bench, None, Works::READY);
        bench.index.state.extensions_off.insert(id.to_owned());
        assert!(!tags(&bench.index, mac).contains("phone:ready"));
    }

    #[test]
    fn devices_that_get_a_connector_say_what_its_tools_are() {
        let mut bench = Bench::new();
        let connector = ConnectorId::made_at(1);
        let (first, second) = (bench.computer("atlas", &[]), bench.computer("forge", &[]));
        let other = bench.computer("gpu", &[]);
        bench.device(other).no_threads = true;
        let at = |url: &str| McpServer::Http {
            url: url.into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        let now = at("https://mcp.sentry.dev/mcp");
        let its = Connector {
            name: "Sentry".into(),
            server: now.clone(),
            used_in: ProjectScope::default(),
        };
        bench.index.state.connectors.insert(connector, its);
        let project = bench.index.state.projects.get_mut(&bench.project);
        project.unwrap().connectors.insert(connector);
        let mut looks = |worker: DeviceId, looked_ms: u64, server: String| {
            let its = ConnectorUse {
                looked_ms,
                server,
                ..ConnectorUse::default()
            };
            let info = bench.index.workers.get_mut(&worker).unwrap();
            info.connectors.used.insert(connector, its);
            let looked = looked_at_its_tools(&bench.index, connector).into_iter();
            looked.map(|(worker, _)| worker).collect::<Vec<_>>()
        };
        assert_eq!(looks(first, 0, String::new()), []);
        assert_eq!(looks(other, 90, now.mark()), [other], "nobody else has");
        assert_eq!(looks(first, 5, now.mark()), [first]);
        assert_eq!(looks(second, 7, String::new()), [first]);
        let before = at("https://mcp.sentry.dev/old").mark();
        assert_eq!(looks(second, 8, before), [first]);
    }
    #[test]
    fn a_command_for_one_project_is_only_tried_where_that_project_is() {
        let mut bench = Bench::new();
        let connector = ConnectorId::made_at(1);
        let (here, could) = (bench.computer("atlas", &[]), bench.computer("forge", &[]));
        let project = bench.project;
        bench.index.state.connectors.insert(
            connector,
            Connector {
                name: "Notes".into(),
                server: McpServer::Command {
                    command: "./notes".into(),
                    args: vec![],
                    secrets: vec![],
                },
                used_in: LegacyScope::Project(project).into(),
            },
        );
        bench.index.state.share_connectors();
        let info = bench.index.workers.get_mut(&here).unwrap();
        info.projects.has.insert(project);
        let tries =
            |bench: &Bench| [here, could].map(|id| may_try_connector(&bench.index, id, connector));
        assert!(gets_connector(&bench.index, could, connector));
        assert_eq!(tries(&bench), [true, false]);
        let its = bench.index.state.connectors.get_mut(&connector).unwrap();
        let device = &bench.index.state.devices[&could];
        assert!(!could_get_connector(device, its));
        its.used_in = ProjectScope::default();
        assert!(could_get_connector(device, its));
        assert_eq!(tries(&bench), [true, true]);
    }

    #[test]
    fn projects_beside_are_only_those_of_exactly_its_group_that_run_here() {
        let mut bench = Bench::new();
        let (here, own) = (bench.computer("here", &[]), bench.project);
        let mut project = |at: u64, name: &str, group: Option<&str>, remote: Option<&str>| {
            let shared = Project {
                name: name.into(),
                group: group.map(str::to_owned),
                remote: remote.map(str::to_owned),
                ..Project::default()
            };
            let id = ProjectId::made_at(at);
            bench.index.state.projects.insert(id, shared);
            id
        };
        project(
            1001,
            "web",
            None,
            Some("https://dana:k1@git.acme.dev/Web.git"),
        );
        let elsewhere = project(1002, "notes", None, None);
        let work = project(
            1003,
            "billing",
            Some("Work"),
            Some("git@github.com:acme/pay.git"),
        );
        let chats = ChatId::made_at(1004);
        let room = ChatRoom::default();
        bench.index.state.chats.insert(chats, room);
        let names = |bench: &Bench, own: ThreadTarget| {
            let all = projects_beside(&bench.index, here, own).into_iter();
            all.map(|its| (its.name, its.repository.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        let is = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            let all = all.iter();
            all.map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        let web = ("web", "git.acme.dev/web");
        assert_eq!(names(&bench, own.into()), is(&[("api", "acme/api"), web]));
        assert_eq!(names(&bench, chats.into()), is(&[("api", "acme/api"), web]));
        assert_eq!(names(&bench, work.into()), is(&[("billing", "acme/pay")]));
        assert_eq!(names(&bench, ProjectId::made_at(9).into()), []);
        let state = &bench.index.state;
        let everywhere = all_beside(state, own).into_iter().map(|its| its.name);
        assert_eq!(everywhere.collect::<Vec<_>>(), ["api", "web", "notes"]);
        assert!(shares_a_group(state, own, chats) && !is_beside(state, own, chats));
        assert!(!shares_a_group(state, own, work) && !shares_a_group(state, work, own));
        bench.info(here).projects.has.insert(elsewhere);
        let all = is(&[("api", "acme/api"), web, ("notes", "")]);
        assert_eq!(names(&bench, own.into()), all);
    }

    fn with_a_space(bench: &mut Bench, group: Option<&str>, owner: DeviceId) -> SpaceId {
        let space = SpaceId::made_at(1);
        let its = SpaceSummary {
            thread_id: ThreadId::made_at(1),
            owner_device_id: owner,
            name: "Launch".into(),
            group: group.map(str::to_owned),
            icon: None,
            linked_projects: BTreeSet::new(),
            inputs_rev: 1,
            has_begun: false,
            unavailable: false,
            deleting: false,
            memory_hash: None,
            files_rev: 0,
        };
        bench.index.spaces.insert(space, its);
        bench.index.state.spaces = spaces::refs(&bench.index.spaces);
        space
    }

    #[test]
    fn a_space_reaches_the_projects_of_its_group_wherever_they_run() {
        let mut bench = Bench::new();
        let [here, there] = ["here", "there"].map(|name| bench.computer(name, &[]));
        let notes = ProjectId::made_at(1002);
        let shared = Project {
            name: "notes".into(),
            ..Project::default()
        };
        bench.index.state.projects.insert(notes, shared.clone());
        let work = Project {
            group: Some("Work".into()),
            ..shared
        };
        let others = ProjectId::made_at(1003);
        bench.index.state.projects.insert(others, work);
        let space = with_a_space(&mut bench, None, here);
        let names = |bench: &Bench| {
            let all = projects_beside(&bench.index, here, space).into_iter();
            all.map(|its| its.name).collect::<Vec<_>>()
        };
        assert_eq!(names(&bench), ["api"]);
        bench.info(there).projects.has.insert(notes);
        bench.info(there).projects.has.insert(others);
        assert_eq!(names(&bench), ["api", "notes"]);
        bench.info(there).online = false;
        assert_eq!(names(&bench), ["api"]);
        let state = &bench.index.state;
        assert!(may_reach(state, space.into(), notes.into()));
        assert!(!may_reach(state, space.into(), others.into()));
        assert!(!is_beside(state, notes, space), "it's no project");

        let default_chat = ChatId::made_at(1004);
        let work_chat = ChatId::made_at(1005);
        bench
            .index
            .state
            .chats
            .insert(default_chat, ChatRoom::default());
        bench.index.state.chats.insert(
            work_chat,
            ChatRoom {
                group: Some("Work".into()),
                ..ChatRoom::default()
            },
        );
        let state = &bench.index.state;
        assert!(may_start_below(state, space, notes));
        assert!(!may_start_below(state, space, others));
        assert!(may_start_below(state, space, default_chat));
        assert!(!may_start_below(state, space, work_chat));
        assert!(!may_start_below(state, notes, default_chat));
        assert!(!may_start_below(state, space, space));
    }

    #[test]
    fn a_space_starts_with_a_profile_of_its_group_on_its_own_device() {
        let mut bench = Bench::new();
        let [here, there] = ["here", "there"].map(|name| bench.computer(name, &[]));
        let own = bench.profile("Work", Some("Work"), &[here]);
        let other = bench.profile("Play", Some("Play"), &[here]);
        let elsewhere = bench.profile("Elsewhere", Some("Work"), &[there]);
        let space = with_a_space(&mut bench, Some("Work"), here);
        let can = |bench: &Bench, profile| {
            let can = can_start_space(&bench.index, space, profile, "m");
            can.map_err(|why| why.words)
        };
        assert_eq!(can(&bench, own), Ok(()));
        assert_eq!(
            can(&bench, other).unwrap_err(),
            "Play is only for Play projects"
        );
        let refused = can(&bench, elsewhere).unwrap_err();
        assert_eq!(refused, "Elsewhere isn't signed in on here");
        assert!(groups(&bench.index.state).contains("Work"));
        bench.info(here).online = false;
        assert_eq!(can(&bench, own).unwrap_err(), "here is offline");
        assert_eq!(runs_space(&bench.index, here, space), Ok(()));
        let device = bench.index.state.devices.get_mut(&here).unwrap();
        device.no_threads = true;
        let refused = "here doesn't run threads".to_owned();
        assert_eq!(can(&bench, own), Err(refused.clone()));
        assert_eq!(runs_space(&bench.index, here, space), Err(refused));
    }

    #[test]
    fn three_worker_placement_hard_filters_missing_agents_and_keeps_legacy_workers() {
        use crate::api::agents::{AgentMissing, AgentVersion, ProgramSource};

        let mut bench = Bench::new();
        let (a, b, c) = (
            bench.computer("a", &["fleet"]),
            bench.computer("b", &["fleet"]),
            bench.computer("c", &["fleet"]),
        );
        let codex = bench.profile("Codex", None, &[a, b, c]);
        let name = Harness::Codex.reported_as().to_owned();
        let project = bench.project;

        bench.info(a).agents.installed = vec![name.clone()];
        bench.info(a).agents.installing = Some(vec![]);
        bench.info(a).agents.versions.insert(
            name.clone(),
            AgentVersion {
                version: "1.2.0".into(),
                is_given: true,
                source: ProgramSource::User,
                ..AgentVersion::default()
            },
        );

        bench.info(b).agents.installed = vec![name.clone()];
        bench.info(b).agents.installing = Some(vec![]);
        bench.info(b).agents.versions.insert(
            name.clone(),
            AgentVersion {
                version: "1.2.0".into(),
                is_given: false,
                source: ProgramSource::Managed,
                ..AgentVersion::default()
            },
        );

        bench.info(c).projects.has.insert(project);
        bench.info(c).agents.installed.clear();
        bench.info(c).agents.installing = Some(vec![]);
        bench.info(c).agents.missing.insert(
            name.clone(),
            AgentMissing {
                can_install: true,
                found_version: None,
                from: Some("https://acme.dev/".into()),
            },
        );

        assert_eq!(bench.pick(codex, "anywhere"), Ok(a));
        assert_eq!(bench.pick(codex, "fleet"), Ok(a));
        assert_eq!(
            bench.pick(codex, "c"),
            refused("Codex isn't installed on c")
        );

        bench
            .info(c)
            .agents
            .missing
            .get_mut(&name)
            .unwrap()
            .found_version = Some("0.5.0".into());
        assert_eq!(
            bench.pick(codex, "c"),
            refused("Codex on c is 0.5.0, which is too old")
        );

        bench.info(a).online = false;
        assert_eq!(bench.pick(codex, "anywhere"), Ok(b));
        bench.info(b).online = false;
        assert_eq!(
            pick(&bench.index, project, codex, None, &Where::Anywhere)
                .unwrap_err()
                .why,
            PlacementErrorKind::Offline
        );

        let d = bench.computer("d", &["fleet"]);
        bench.info(d).agents.profiles.insert(codex);
        assert_eq!(bench.pick(codex, "anywhere"), Ok(d));

        bench.info(a).agents.installed.clear();
        bench
            .info(a)
            .agents
            .missing
            .insert(name.clone(), AgentMissing::default());
        bench.info(b).agents.installed.clear();
        bench
            .info(b)
            .agents
            .missing
            .insert(name.clone(), AgentMissing::default());
        bench.info(d).agents.installed.clear();
        bench
            .info(d)
            .agents
            .missing
            .insert(name.clone(), AgentMissing::default());
        assert_eq!(
            bench.pick(codex, "anywhere"),
            refused("Codex isn't installed on any device")
        );
    }
}
