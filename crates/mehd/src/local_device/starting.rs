use super::LocalDevice;
use crate::{
    git_proxy::ProxyUse,
    habitat::{self, HabitatLocation, NewSandbox, sandbox::layout::SandboxLayout},
    repository::{self, Toward},
    search_path,
    worker::{NewThread, WorkerError},
};
use meh_daemon_common::{files::CanSee, formatting::error_string};
use meh_link::{
    api::{Commits, StartThread, file_transfer::FileBundle, gateway_rpc},
    habitat::{HabitatKind, validate_non_code_habitat, validate_project_habitat},
    placement::{self, NOT_IN_A_PROJECT},
    rpc::RpcError,
    shared::shares,
};
use meh_proto::{
    extension::{ExtensionMetadata, may_note},
    id::{DeviceId, ProfileId, ThreadId},
    thread::ThreadTarget,
};
use std::path::{Path, PathBuf};

const NOBODY_SAID_WHERE: &str = "the gateway has to update before it can start that";

enum Base {
    Parent(Option<Commits>),
    DefaultBranch,
}

impl LocalDevice {
    pub(super) fn lets_threads_start(&self) {
        if !self.info().is_getting_ready {
            self.0.worker.knows_accounts();
            self.0.readiness.set_ready();
        }
    }

    pub(super) async fn starts(
        &self,
        asked: gateway_rpc::Start,
        device: Option<DeviceId>,
    ) -> Result<ThreadId, RpcError> {
        if let Some(extension) = &asked.extension {
            self.works_here(extension).await?;
        }
        let base = match asked.in_another_project {
            true => Base::DefaultBranch,
            false => Base::Parent(asked.from),
        };
        let device = device.or_else(|| {
            let parent = asked.start.parent?;
            self.0.worker.planned_person(parent, asked.start.id)
        });
        self.start_from(*asked.start, base, asked.parcel, device, asked.automation)
            .await
    }

    pub async fn start(
        &self,
        start: StartThread,
        from: Option<Commits>,
        parcel: Option<FileBundle>,
        device: Option<DeviceId>,
    ) -> Result<ThreadId, RpcError> {
        self.start_from(start, Base::Parent(from), parcel, device, None)
            .await
    }

    async fn start_from(
        &self,
        mut start: StartThread,
        base: Base,
        parcel: Option<FileBundle>,
        device: Option<DeviceId>,
        automation: Option<meh_link::api::automations::AutomationRunContext>,
    ) -> Result<ThreadId, RpcError> {
        let only = self.0.worker.only_start(start.id).await;
        if self.0.worker.has_begun(start.id)? {
            return Ok(start.id);
        }
        let state = self.state();
        let target = start.target;
        let project = match target {
            ThreadTarget::Project(id) => Some(state.projects.get(&id).ok_or("no such project")?),
            ThreadTarget::Chat(_) => None,
            ThreadTarget::Space(_) => return Err(NOT_IN_A_PROJECT.into()),
        };
        let group = state
            .group_of(target)
            .ok_or(placement::was_removed(target))?;
        for (by, note) in &start.notes {
            may_note(&ExtensionMetadata::new(), by, note)?;
        }
        let profile = state.profile(start.profile)?;
        if let Some(only) = &profile.group
            && !shares(group, &profile.group)
        {
            return Err(format!("{} is only for {only} projects", profile.name).into());
        }
        self.may_run_in(group)?;
        let habitat = start.habitat.ok_or(NOBODY_SAID_WHERE)?;
        match project {
            Some(project) => validate_project_habitat(habitat, project)?,
            None => validate_non_code_habitat(habitat, "a chat")?,
        }
        if let Some(harness) = self.0.catalog.harness(start.profile)
            && self.0.catalog.agents().is_some()
        {
            self.use_agent(harness, true);
        }
        search_path::to_start(start.id).await;
        let is_chat = target.is_chat();
        let is_folder = project.is_some_and(|its| its.is_folder);
        let _its_repo_stays = self.0.repos.stay().await;
        let worker = &self.0.worker;
        let (from, parent) = match base {
            Base::Parent(from) => (from, start.parent),
            Base::DefaultBranch => (None, None),
        };
        let parent = parent.map(|parent| {
            let local = worker.local(parent)?;
            let habitat = worker.habitat_of(parent, &local);
            Ok::<_, WorkerError>((local, habitat))
        });
        let is_sandboxed = match &parent {
            Some(Ok((parent, _))) => matches!(parent.lives_in, HabitatLocation::Sandbox(_)),
            _ => habitat == HabitatKind::Sandbox,
        };
        let used = ProxyUse::to_read(is_sandboxed);
        let repo = match (target.project(), &parent) {
            (Some(project), _) => self.repo_for(project, start.parent, used).await?,
            (None, Some(Ok((parent, _)))) => parent.repo.clone(),
            (None, _) => self.start_chat(start.id).await?,
        };
        let at = repo.clone();
        let mut not_fetched = None;
        let from = if is_folder {
            String::new()
        } else {
            match (parent, from) {
                (Some(Ok((_, habitat))), _) => habitat
                    .thread_branch_tip_or_saved_head()
                    .await
                    .map_err(error_string)?,
                (Some(Err(_)), Some(commits)) => {
                    let commit = commits.commit.clone();
                    let git_proxy = self.git_proxy(&at, Toward::Fetching, used).await;
                    let receive =
                        move || repository::receive(&at, &commits, None, git_proxy.as_ref());
                    meh_telemetry::blocking(receive)
                        .await
                        .map_err(error_string)?
                        .map_err(error_string)?;
                    commit
                }
                (Some(Err(error)), None) => return Err(error_string(error).into()),
                (None, _) => {
                    let git_proxy = self.git_proxy(&at, Toward::Fetching, used).await;
                    let start = meh_telemetry::blocking(move || {
                        repository::start_point(&at, git_proxy.as_ref())
                    })
                    .await
                    .map_err(error_string)?
                    .map_err(error_string)?;
                    not_fetched = start.not_fetched;
                    start.commit
                }
            }
        };
        let root = match project {
            Some(project) if project.is_folder => PathBuf::new(),
            Some(project) => self.0.home.worktrees().join(habitat::slug(&project.name)),
            None => self.0.home.chats(),
        };
        if !is_folder {
            std::fs::create_dir_all(&root).map_err(error_string)?;
        }
        let sandbox = match is_sandboxed {
            false => None,
            true => Some(self.new_sandbox(start.id, start.profile, &repo).await?),
        };
        if let Some(parcel) = &parcel {
            let can_see = CanSee::of_one(sandbox.is_some());
            let links = self.receive_transfer((start.id, can_see), parcel).await?;
            start.content.splice(0..0, links);
        }
        let setup = project.filter(|its| !its.is_folder);
        let setup = setup.map(|its| its.setup.clone()).unwrap_or_default();
        let is_person =
            meh_proto::event::Author::of(device, start.sender.as_ref(), start.artifact.as_ref())
                .is_a_person();
        let new = NewThread {
            sandbox,
            id: start.id,
            title: start.title,
            target,
            profile: start.profile,
            choice: start.choice,
            repo,
            is_chat,
            opens: is_folder.then_some(HabitatLocation::Folder),
            root,
            from,
            parent: start.parent,
            sender: start.sender,
            artifact: start.artifact,
            message: start.message,
            content: start.content,
            device: is_person.then_some(device).flatten(),
            setup,
            notes: start.notes,
            not_fetched,
            automation,
        };
        let has_parent = new.parent.is_some();
        let thread = self.0.worker.create_alone(new, &only).await?;
        if has_parent {
            let _ = self.resolve_space_for(thread).await;
        }
        self.knows_the_branch_of(thread);
        Ok(thread)
    }

    fn may_run_in(&self, group: &Option<String>) -> Result<(), String> {
        let held = self.0.held.lock().unwrap();
        let own = held.settings.state().devices.get(&self.0.own);
        placement::may_run_in(own.ok_or("this device was removed")?, group)
    }

    async fn new_sandbox(
        &self,
        thread: ThreadId,
        profile: ProfileId,
        repo: &Path,
    ) -> Result<NewSandbox, String> {
        self.model_service_for_profile(profile)?;
        let can = self.0.runtime.check_sandboxes_available().await;
        can.map_err(|its| its.reason)?;
        let home = &self.0.home;
        Ok(NewSandbox {
            layout: SandboxLayout::for_thread(&home.sandboxes(), thread),
            stores: home.stores(),
            git_proxy: self
                .git_proxy(repo, Toward::Fetching, ProxyUse::Always)
                .await,
        })
    }

    async fn start_chat(&self, thread: ThreadId) -> Result<PathBuf, String> {
        let repo = self.0.home.chat_repositories().join(thread.to_string());
        let at = repo.clone();
        let started = meh_telemetry::blocking(move || habitat::start_chat(&at)).await;
        started.map_err(error_string)?.map_err(error_string)?;
        Ok(repo)
    }
}
