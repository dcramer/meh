use super::{LocalDevice, TRY_AGAIN};
use crate::{
    habitat::HabitatLocation,
    log_error, now_ms, search_path,
    space_folder::{self, SpaceFolder, SpaceFolderError},
    worker::{NewThread, PreparedSpace, Said, WorkerError},
};
use meh_daemon_common::formatting::error_string;
use meh_daemon_common::icon_drawing::LARGEST_UPLOAD;
use meh_daemon_common::space_instructions::render_agents_md;
use meh_link::{
    api::{
        ancestors,
        spaces::{
            SpaceContext, SpaceFileText, SpaceFiles, SpaceIconChange, SpaceInputs, SpaceMemory,
            StartSpace,
        },
        worker_rpc,
    },
    pairing::Bytes,
    placement,
    rpc::{RpcError, RpcErrorKind},
    shared::shares,
};
use meh_proto::{
    event::EventKind,
    id::{DeviceId, ProjectId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};
use tokio::sync::watch;

const KNOWN: &str = "spaces";
const NOT_KNOWN: &str = "this device hasn't heard of this space yet. Try again once it's connected";
const MAX_CACHED_REMOTE_THREADS: usize = 2048;
const RESOLVE_SPACE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct KnownSpace {
    inputs: SpaceInputs,
    project_names: BTreeMap<ProjectId, String>,
    memory_hash: Option<String>,
}

type KnownSpaces = BTreeMap<SpaceId, KnownSpace>;

pub(super) struct SpacesHere {
    known: Mutex<KnownSpaces>,
    memory_changed: watch::Sender<()>,
    remote_threads: Mutex<BTreeMap<ThreadId, (ThreadTarget, Option<ThreadId>)>>,
}

impl SpacesHere {
    pub(super) fn load(worker: &crate::worker::Worker) -> Result<Self, WorkerError> {
        Ok(Self {
            known: Mutex::new(worker.setting(KNOWN)?),
            memory_changed: watch::Sender::default(),
            remote_threads: Mutex::new(BTreeMap::new()),
        })
    }

    pub(super) fn is_broken(&self) -> bool {
        self.known.is_poisoned() || self.remote_threads.is_poisoned()
    }
}

impl LocalDevice {
    fn space_folder(&self, space: SpaceId) -> SpaceFolder {
        SpaceFolder::new(&self.home().spaces(), space)
    }

    pub(super) fn note_remote_threads(&self, known: &BTreeMap<ThreadId, worker_rpc::KnownThread>) {
        if known.is_empty() {
            return;
        }
        let mut remote = self.0.spaces.remote_threads.lock().unwrap();
        for (id, its) in known {
            let entry = (its.listed.target, its.listed.summary.parent);
            let keep_new = (its.listed.target.space().is_some()
                || its.listed.summary.parent.is_some())
                && remote.len() < MAX_CACHED_REMOTE_THREADS;
            if remote.contains_key(id) || keep_new {
                remote.insert(*id, entry);
            }
        }
    }

    pub(crate) fn known_space_name(&self, space: SpaceId) -> Option<String> {
        let known = self.0.spaces.known.lock().unwrap();
        let name = &known.get(&space)?.inputs.name;
        (!name.trim().is_empty()).then(|| name.clone())
    }

    fn space_is_reachable(
        state: &meh_link::shared::State,
        thread_target: ThreadTarget,
        space: SpaceId,
    ) -> bool {
        if thread_target == ThreadTarget::Space(space) {
            return state.spaces.is_empty() || state.spaces.contains_key(&space);
        }
        state.spaces.contains_key(&space)
            && placement::may_reach(state, ThreadTarget::Space(space), thread_target)
    }

    fn space_by_root_thread(
        state: &meh_link::shared::State,
        thread_target: ThreadTarget,
        thread: ThreadId,
    ) -> Option<SpaceId> {
        state
            .spaces
            .iter()
            .find(|(_, its)| its.thread_id == Some(thread))
            .map(|(&space, _)| space)
            .filter(|space| Self::space_is_reachable(state, thread_target, *space))
    }

    pub fn space_for(&self, thread: ThreadId) -> Option<SpaceId> {
        let target = self.0.worker.target(thread).ok()?;
        let state = self.state();
        if let Some(space) = target.space() {
            return Self::space_is_reachable(&state, target, space).then_some(space);
        }
        if let Ok(local) = self.0.worker.local(thread)
            && let Some(ThreadTarget::Space(space)) = local.automation.map(|its| its.owner)
        {
            return Self::space_is_reachable(&state, target, space).then_some(space);
        }
        let space_by_thread = |id: ThreadId| -> Option<SpaceId> {
            if let Ok(found) = self.0.worker.target(id)
                && let Some(space) = found.space()
            {
                return Self::space_is_reachable(&state, target, space).then_some(space);
            }
            if let Some(space) = Self::space_by_root_thread(&state, target, id) {
                return Some(space);
            }
            self.0
                .spaces
                .remote_threads
                .lock()
                .unwrap()
                .get(&id)
                .and_then(|(found, _)| found.space())
                .filter(|space| Self::space_is_reachable(&state, target, *space))
        };
        let parent_of = |id: ThreadId| -> Option<ThreadId> {
            if let Ok(summary) = self.0.worker.summary(id) {
                return summary.parent;
            }
            self.0
                .spaces
                .remote_threads
                .lock()
                .unwrap()
                .get(&id)
                .and_then(|(_, parent)| *parent)
        };
        ancestors(thread, parent_of).find_map(space_by_thread)
    }

    pub async fn resolve_space_for(&self, thread: ThreadId) -> Option<SpaceId> {
        let target = self.0.worker.target(thread).ok()?;
        if let Some(space) = target.space() {
            let state = self.state();
            return Self::space_is_reachable(&state, target, space).then_some(space);
        }
        if let Ok(local) = self.0.worker.local(thread)
            && let Some(ThreadTarget::Space(space)) = local.automation.map(|its| its.owner)
        {
            let state = self.state();
            return Self::space_is_reachable(&state, target, space).then_some(space);
        }
        let first_parent = self.0.worker.summary(thread).ok()?.parent?;
        let mut seen = BTreeSet::from([thread]);
        let mut current = Some(first_parent);
        while let Some(id) = current {
            if !seen.insert(id) {
                break;
            }
            if let Ok(local_target) = self.0.worker.target(id) {
                if let Some(space) = local_target.space() {
                    let state = self.state();
                    return Self::space_is_reachable(&state, target, space).then_some(space);
                }
                current = self.0.worker.summary(id).ok().and_then(|s| s.parent);
                continue;
            }
            {
                let state = self.state();
                if let Some(space) = Self::space_by_root_thread(&state, target, id) {
                    return Some(space);
                }
            }
            let looked = tokio::time::timeout(
                RESOLVE_SPACE_TIMEOUT,
                self.lookup_thread_in_group(target, id),
            )
            .await;
            match looked {
                Ok(Ok(Some(known))) => {
                    let next = known.listed.summary.parent;
                    let found_target = known.listed.target;
                    let mut remote = self.0.spaces.remote_threads.lock().unwrap();
                    if remote.contains_key(&id) || remote.len() < MAX_CACHED_REMOTE_THREADS {
                        remote.insert(id, (found_target, next));
                    }
                    drop(remote);
                    if let Some(space) = found_target.space() {
                        let state = self.state();
                        return Self::space_is_reachable(&state, target, space).then_some(space);
                    }
                    current = next;
                }
                Ok(Ok(None)) => {
                    self.0.spaces.remote_threads.lock().unwrap().remove(&id);
                    break;
                }
                Ok(Err(_)) | Err(_) => {
                    let cached = self
                        .0
                        .spaces
                        .remote_threads
                        .lock()
                        .unwrap()
                        .get(&id)
                        .copied();
                    match cached {
                        Some((found_target, next)) => {
                            if let Some(space) = found_target.space() {
                                let state = self.state();
                                if Self::space_is_reachable(&state, target, space) {
                                    return Some(space);
                                }
                            }
                            current = next;
                        }
                        None => break,
                    }
                }
            }
        }
        None
    }

    pub(crate) async fn read_space_context_from_agent(
        &self,
        space: SpaceId,
        thread: ThreadId,
        memory_offset: Option<usize>,
        memory_limit: Option<usize>,
    ) -> Result<SpaceContext, String> {
        let asked = worker_rpc::ReadSpaceContext {
            space,
            thread,
            memory_offset,
            memory_limit,
        };
        self.ask(asked)
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    pub(crate) async fn read_space_file_from_agent(
        &self,
        space: SpaceId,
        thread: ThreadId,
        path: String,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> Result<SpaceFileText, String> {
        let asked = worker_rpc::ReadSpaceFile {
            space,
            thread,
            path,
            offset,
            limit,
        };
        self.ask(asked)
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    async fn in_space_folder<T: Send + 'static>(
        &self,
        space: SpaceId,
        work: impl FnOnce(&SpaceFolder) -> Result<T, SpaceFolderError> + Send + 'static,
    ) -> Result<T, RpcError> {
        let folder = self.space_folder(space);
        let done = meh_telemetry::blocking(move || work(&folder)).await;
        done.map_err(error_string)?.map_err(RpcError::from)
    }

    fn change_known_spaces<T>(
        &self,
        change: impl FnOnce(&mut KnownSpaces) -> T,
    ) -> Result<T, WorkerError> {
        let mut known = self.0.spaces.known.lock().unwrap();
        let mut next = known.clone();
        let changed = change(&mut next);
        if next != *known {
            self.worker().set_setting(KNOWN, &next)?;
            *known = next;
        }
        Ok(changed)
    }

    fn known_project_names(&self, linked: &BTreeSet<ProjectId>) -> BTreeMap<ProjectId, String> {
        let held = self.0.held.lock().unwrap();
        let projects = &held.settings.state().projects;
        let names = linked
            .iter()
            .filter_map(|id| Some((*id, projects.get(id)?.name_with_repository())));
        names.collect()
    }

    fn cache_space_inputs(
        &self,
        all: impl IntoIterator<Item = (SpaceId, SpaceInputs)>,
        only_newer: bool,
    ) -> Result<(), WorkerError> {
        let all: Vec<_> = all
            .into_iter()
            .map(|(space, inputs)| {
                let names = self.known_project_names(&inputs.linked_projects);
                (space, inputs, names)
            })
            .collect();
        self.change_known_spaces(|known| {
            for (space, inputs, names) in all {
                let its = known.entry(space).or_default();
                if !only_newer || inputs.inputs_rev >= its.inputs.inputs_rev {
                    its.inputs = inputs;
                    its.project_names.extend(names);
                }
            }
        })
    }

    pub(super) async fn use_space_inputs(
        &self,
        all: BTreeMap<SpaceId, SpaceInputs>,
    ) -> Result<(), WorkerError> {
        let names: Vec<_> = all
            .iter()
            .map(|(space, inputs)| (*space, inputs.name.clone()))
            .collect();
        self.cache_space_inputs(all, false)?;
        for (space, name) in names {
            for thread in self.threads_of_space(space)? {
                if self.worker().summary(thread)?.title != name {
                    self.worker().rename(thread, name.clone()).await?;
                }
            }
        }
        self.0.spaces.memory_changed.send_replace(());
        Ok(())
    }

    fn threads_of_space(&self, space: SpaceId) -> Result<Vec<ThreadId>, WorkerError> {
        let all = self.worker().all()?.into_iter();
        let its = all.filter(|(_, (target, _))| *target == ThreadTarget::Space(space));
        Ok(its.map(|(thread, _)| thread).collect())
    }

    pub(super) fn report_space_folders(&self) {
        let found = space_folder::existing(&self.home().spaces());
        if let Some(folders) = log_error("couldn't list the folders of spaces", found) {
            self.set_info(|info| info.spaces.folders = folders);
        }
    }

    pub(super) fn prepare_space(&self, space: SpaceId) -> Result<PreparedSpace, String> {
        let folder = self.space_folder(space);
        let linked = {
            let known = self.0.spaces.known.lock().unwrap();
            known
                .get(&space)
                .ok_or(NOT_KNOWN)?
                .inputs
                .linked_projects
                .clone()
        };
        let names = self.known_project_names(&linked);
        let memory = folder.snapshot(now_ms()).ok();
        let synced = (|| {
            let known = self.change_known_spaces(|known| {
                let its = known.entry(space).or_default();
                its.project_names.extend(names);
                let linked = &its.inputs.linked_projects;
                its.project_names.retain(|id, _| linked.contains(id));
                if let Some(memory) = memory {
                    its.memory_hash.get_or_insert(memory.content_hash);
                }
                its.clone()
            });
            let its = known.map_err(std::io::Error::other)?;
            let text = render_agents_md(&its.inputs, &its.project_names);
            Ok((its.inputs.inputs_rev, folder.sync_instructions(&text)?))
        })();
        if matches!(synced, Err(SpaceFolderError::Missing)) {
            self.report_space_folders();
        }
        let (inputs_rev, instructions) = synced.map_err(error_string)?;
        Ok(PreparedSpace {
            inputs_rev,
            are_overridden: instructions.are_overridden,
        })
    }

    pub(super) async fn apply_newer_space_inputs(
        &self,
        space: SpaceId,
        inputs: SpaceInputs,
    ) -> Result<bool, WorkerError> {
        let name = inputs.name.clone();
        let names = self.known_project_names(&inputs.linked_projects);
        let applied = self.change_known_spaces(|known| {
            let its = known.entry(space).or_default();
            if inputs.inputs_rev < its.inputs.inputs_rev {
                return false;
            }
            its.inputs = inputs;
            its.project_names.extend(names);
            true
        })?;
        if applied {
            for thread in self.threads_of_space(space)? {
                if self.worker().summary(thread)?.title != name {
                    self.worker().rename(thread, name.clone()).await?;
                }
            }
            self.0.spaces.memory_changed.send_replace(());
        }
        Ok(applied)
    }

    pub(crate) async fn update_space_from_agent(
        &self,
        space: SpaceId,
        thread: ThreadId,
        patch: meh_spaces::SpaceUpdatePatch,
    ) -> Result<meh_spaces::SpaceUpdateOutcome, String> {
        let (before_rev, before_brief) = {
            let known = self.0.spaces.known.lock().unwrap();
            let its = known.get(&space);
            (
                its.map(|its| its.inputs.inputs_rev),
                its.map(|its| its.inputs.brief.clone()),
            )
        };
        let requested_brief = patch.brief.clone();
        let requested_inputs_change = patch.name.is_some()
            || patch.brief.is_some()
            || !patch.link_projects.is_empty()
            || !patch.unlink_projects.is_empty();
        let icon = match patch.icon {
            Some(meh_spaces::SpaceIconPatch::Set(icon)) => Some(SpaceIconChange::Set { icon }),
            Some(meh_spaces::SpaceIconPatch::Reset) => Some(SpaceIconChange::Reset),
            Some(meh_spaces::SpaceIconPatch::ImagePath(path)) => {
                let read = self
                    .read_file(thread, &path, LARGEST_UPLOAD as u64)
                    .await
                    .map_err(|error| error.text)?;
                if read.bytes.is_empty() {
                    return Err("that file is empty".to_owned());
                }
                Some(SpaceIconChange::Upload {
                    bytes: Bytes(read.bytes),
                })
            }
            None => None,
        };
        let asked = worker_rpc::UpdateSpace {
            space,
            thread,
            name: patch.name,
            brief: patch.brief,
            link_projects: patch.link_projects,
            unlink_projects: patch.unlink_projects,
            icon,
        };
        let updated = self
            .ask(asked)
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)?;
        let updated_rev = updated.inputs.inputs_rev;
        let rev_bumped = before_rev != Some(updated_rev);
        let this_call_bumped = updated
            .inputs_updated
            .unwrap_or(requested_inputs_change && rev_bumped);
        let brief_updated = updated.brief_updated.unwrap_or_else(|| {
            requested_brief
                .as_deref()
                .is_some_and(|now| before_brief.as_deref() != Some(now))
        });
        let linked_projects: Vec<String> = {
            let state = self.state();
            updated
                .summary
                .linked_projects
                .iter()
                .map(|id| state.project_name(*id).to_string())
                .collect()
        };
        let mut agents_md_updated = false;
        let mut note = None;
        if updated.summary.owner_device_id == self.own() {
            match self.apply_newer_space_inputs(space, updated.inputs).await {
                Ok(applied) if this_call_bumped && applied => {
                    let local_device = self.clone();
                    let prepared =
                        meh_telemetry::blocking(move || local_device.prepare_space(space)).await;
                    match prepared.map_err(error_string).and_then(|res| res) {
                        Ok(prepared) => {
                            agents_md_updated = true;
                            if thread == updated.summary.thread_id {
                                log_error(
                                    "couldn't note space inputs seen after space_update",
                                    self.worker()
                                        .note_space_inputs_seen(thread, updated_rev)
                                        .await,
                                );
                            }
                            if prepared.are_overridden {
                                note = Some(
                                    "AGENTS.override.md exists in this folder and may override \
                                     AGENTS.md."
                                        .to_owned(),
                                );
                            }
                        }
                        Err(error) => {
                            tracing::warn!(
                                "exception.message" = %error,
                                "couldn't refresh AGENTS.md after space_update"
                            );
                            note = Some(format!(
                                "Saved on gateway, but couldn't refresh AGENTS.md locally: {error}"
                            ));
                        }
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        "exception.message" = %error,
                        "couldn't cache space inputs after space_update"
                    );
                    note = Some(format!(
                        "Saved on gateway, but couldn't refresh local Space cache: {error}"
                    ));
                }
            }
        } else if this_call_bumped {
            note = Some(
                "Saved on gateway; any AGENTS.md changes will refresh on the Space's owner device."
                    .to_owned(),
            );
        }
        Ok(meh_spaces::SpaceUpdateOutcome {
            space,
            summary: updated.summary,
            linked_projects,
            brief_updated,
            agents_md_updated,
            note,
        })
    }

    pub(super) async fn create_space_folder(
        &self,
        space: SpaceId,
        inputs: SpaceInputs,
    ) -> Result<(), RpcError> {
        self.in_space_folder(space, SpaceFolder::create).await?;
        self.cache_space_inputs([(space, inputs)], true)?;
        let local_device = self.clone();
        let prepared = meh_telemetry::blocking(move || local_device.prepare_space(space)).await;
        prepared.map_err(error_string)??;
        self.report_space_folders();
        Ok(())
    }

    pub(super) async fn delete_space_folder(&self, space: SpaceId) -> Result<(), RpcError> {
        for thread in self.threads_of_space(space)? {
            match self.worker().delete(thread).await {
                Err(_) if self.worker().summary(thread).is_err() => {}
                deleted => deleted?,
            }
            self.0.mcp_proxy.forget_thread(self, thread);
        }
        self.in_space_folder(space, SpaceFolder::delete).await?;
        self.change_known_spaces(|known| known.remove(&space))?;
        self.report_space_folders();
        self.measures_soon();
        Ok(())
    }

    pub(super) async fn start_space(
        &self,
        asked: StartSpace,
        device: Option<DeviceId>,
    ) -> Result<ThreadId, RpcError> {
        let StartSpace {
            space,
            thread,
            message,
            profile,
            choice,
            content,
            inputs,
            reply_to,
        } = asked;
        let worker = self.worker();
        let only = worker.only_start(thread).await;
        let title = inputs.name.clone();
        self.cache_space_inputs([(space, inputs)], true)?;
        if worker.has_begun(thread)? {
            if !worker.knows(thread, Some(message))? {
                let said = Said {
                    id: Some(message),
                    reply_to,
                    ..Said::new(content, device)
                };
                worker.hear(thread, said).await?;
            }
            return Ok(thread);
        }
        let state = self.state();
        let its_profile = state.profile(profile)?;
        if let Some(space) = state.spaces.get(&space)
            && let Some(group) = &its_profile.group
            && !shares(&space.group, &its_profile.group)
        {
            return Err(format!("{} is only for {group}", its_profile.name).into());
        }
        if let Some(harness) = self.catalog().harness(profile)
            && self.catalog().agents().is_some()
        {
            self.use_agent(harness, true);
        }
        search_path::to_start(thread).await;
        let folder = self.space_folder(space).path().to_owned();
        let new = NewThread {
            id: thread,
            title: Some(title),
            target: ThreadTarget::Space(space),
            profile,
            choice,
            repo: folder,
            is_chat: false,
            opens: Some(HabitatLocation::Space),
            root: PathBuf::new(),
            from: String::new(),
            sandbox: None,
            parent: None,
            sender: None,
            artifact: None,
            message: Some(message),
            content,
            device,
            setup: Default::default(),
            notes: Default::default(),
            not_fetched: None,
            automation: None,
        };
        let started = worker.create_alone_with_reply(new, &only, reply_to).await;
        if started.is_err() {
            self.report_space_folders();
        }
        Ok(started?)
    }

    pub(super) async fn read_space_memory(&self, space: SpaceId) -> Result<SpaceMemory, RpcError> {
        self.in_space_folder(space, SpaceFolder::memory).await
    }

    pub(super) async fn write_space_memory(
        &self,
        space: SpaceId,
        text: String,
        expected_hash: String,
    ) -> Result<SpaceMemory, RpcError> {
        self.note_changed_memory(space).await?;
        let local_device = self.clone();
        let written = self.in_space_folder(space, move |folder| {
            let mut known = local_device.0.spaces.known.lock().unwrap();
            for thread in local_device
                .threads_of_space(space)
                .map_err(std::io::Error::other)?
            {
                let summary = local_device.worker().summary(thread);
                if summary.is_ok_and(|summary| summary.now().is_running()) {
                    return Err(SpaceFolderError::Running);
                }
            }
            let written = folder.write_memory(&text, &expected_hash)?;
            let snapshot = folder.snapshot(now_ms())?;
            if let Some(its) = known.get_mut(&space) {
                its.memory_hash = Some(snapshot.content_hash);
            }
            let saved = local_device.worker().set_setting(KNOWN, &*known);
            saved.map_err(std::io::Error::other)?;
            Ok(written)
        });
        let written = written.await?;
        self.0.spaces.memory_changed.send_replace(());
        Ok(written)
    }

    pub(super) async fn read_space_files(
        &self,
        space: SpaceId,
        path: String,
    ) -> Result<SpaceFiles, RpcError> {
        self.in_space_folder(space, move |folder| folder.read_files(&path))
            .await
    }

    pub(super) async fn write_space_file(
        &self,
        space: SpaceId,
        path: String,
        bytes: Bytes,
    ) -> Result<(), RpcError> {
        self.in_space_folder(space, move |folder| folder.write_file(&path, &bytes.0))
            .await
    }

    pub(super) async fn remove_space_file(
        &self,
        space: SpaceId,
        path: String,
    ) -> Result<(), RpcError> {
        self.in_space_folder(space, move |folder| folder.remove_file(&path))
            .await
    }

    pub(super) async fn note_changed_memory(&self, space: SpaceId) -> Result<(), RpcError> {
        let snapshot = self.in_space_folder(space, |folder| folder.snapshot(now_ms()));
        let content_hash = snapshot.await?.content_hash;
        let had = self.change_known_spaces(|known| {
            let its = known.get_mut(&space)?;
            its.memory_hash.replace(content_hash.clone())
        })?;
        if had.is_none_or(|had| had == content_hash) {
            return Ok(());
        }
        self.0.spaces.memory_changed.send_replace(());
        for thread in self.threads_of_space(space)? {
            let content_hash = content_hash.clone();
            let changed = EventKind::MemoryChanged { content_hash };
            self.worker().record(thread, changed).await?;
        }
        Ok(())
    }

    pub(super) async fn note_changed_memories(&self) {
        for space in self.known_spaces_here() {
            let noted = self.note_changed_memory(space).await;
            log_error("couldn't look at the memory of a space", noted);
        }
    }

    fn known_spaces_here(&self) -> Vec<SpaceId> {
        let known = self.0.spaces.known.lock().unwrap();
        let known = known.keys().copied().collect::<Vec<_>>().into_iter();
        known
            .filter(|space| self.space_folder(*space).exists())
            .collect()
    }

    pub(super) async fn hand_over_space_memories(&self) {
        let mut changed = self.0.spaces.memory_changed.subscribe();
        let mut has = BTreeMap::new();
        loop {
            changed.mark_unchanged();
            match self.hand_over_changed_memories(&mut has).await {
                Ok(()) if changed.changed().await.is_err() => return,
                Ok(()) => {}
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't hand over the memory of a space");
                    let _ = tokio::time::timeout(TRY_AGAIN, changed.changed()).await;
                }
            }
        }
    }

    async fn hand_over_changed_memories(
        &self,
        has: &mut BTreeMap<SpaceId, String>,
    ) -> Result<(), RpcError> {
        let mut failed = Ok(());
        for space in self.known_spaces_here() {
            let snapshot = self.in_space_folder(space, |folder| folder.snapshot(now_ms()));
            let snapshot = match snapshot.await {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't read the memory of a space");
                    continue;
                }
            };
            let hash = snapshot.content_hash.clone();
            if has.get(&space) == Some(&hash) {
                continue;
            }
            match self.ask(worker_rpc::SpaceMemory { space, snapshot }).await {
                Ok(()) => drop(has.insert(space, hash)),
                Err(error) if error.kind == RpcErrorKind::Gone => {}
                Err(error) => failed = Err(error),
            }
        }
        failed
    }
}

#[cfg(test)]
mod tests;
