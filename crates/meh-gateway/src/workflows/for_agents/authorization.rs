use crate::{GatewayError, Result, shared::access::is_for};
use meh_link::{
    api::{
        Index, StartThread, ThreadCommand, WorkerRequest, ancestors,
        artifacts::{
            CreateArtifactRequest, EditArtifactRequest, ManageArtifactAction,
            WorkerListArtifactsRequest, WorkerManageArtifactRequest,
            WorkerMutateArtifactStateRequest, WorkerReadArtifactRequest,
        },
        worker_rpc,
    },
    placement,
    rpc::RpcError,
};
use meh_proto::{
    artifact::ArtifactScope,
    id::{ArtifactId, DeviceId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use std::collections::BTreeSet;

const NOT_FOR_IT: &str = "this device isn't for that project";
const NOT_ITS_OWN: &str = "a device can only speak for its own threads";
const NOT_ITS_SPACE: &str = "that space is on another device";
const NO_SUCH_SPACE: &str = "that space was deleted";
const NOT_A_SPACE_THREAD: &str = "only a space or one of its subthreads can access that space";
const SPACE_DELETING: &str = "that space is being deleted";
const NOT_BESIDE: &str =
    "a thread can only start others in its project, or outside a sandbox in one of the same group";
const NOT_BELOW: &str = "an agent can only do that to threads below its own";
const NOT_ITS_PARENT: &str = "only the thread directly above it can answer its question";
const NOT_FOR_AGENTS: &str = "an agent can't do that to another thread";
const ARTIFACT_OUT_OF_SCOPE: &str = "this thread doesn't have access to that artifact's scope";
const ARTIFACT_NOT_FOUND: &str = "artifact not found";
const PROMOTE_NOT_ALLOWED: &str = "an artifact can only be promoted to an owning space or project";
const UNATTENDED_NO_FANOUT: &str =
    "an unattended automation run cannot start, send to, or adopt other threads";
const UNATTENDED_NO_SPACE_UPDATE: &str = "an unattended automation run cannot update a space";
const SANDBOXED_NO_SPACE_UPDATE: &str = "a sandboxed thread cannot update a space";
const AUTOMATIONS_DISABLED: &str = "automations are turned off";
const NOT_AN_AUTOMATION_COORDINATOR: &str =
    "only a top-level coordinator thread may manage automations for this scope";
const NOT_AN_AUTOMATION_RUN: &str = "this thread is not an active unpromoted automation run";
const NO_SUCH_AUTOMATION: &str = "automation not found";

fn only_if(is_allowed: bool, why: &str) -> Result<()> {
    match is_allowed {
        true => Ok(()),
        false => Err(GatewayError::Worker(why.into())),
    }
}

pub fn not_for_agents() -> GatewayError {
    GatewayError::Worker(NOT_FOR_AGENTS.into())
}

struct Rights<'a> {
    index: &'a Index,
    device: DeviceId,
}

impl Rights<'_> {
    fn is_for(&self, target: ThreadTarget) -> bool {
        is_for(&self.index.state, self.device, target)
    }

    fn runs(&self, thread: ThreadId) -> bool {
        let listed = self.index.threads.get(&thread);
        listed.is_some_and(|listed| listed.worker == self.device)
    }

    fn above(&self, thread: ThreadId) -> impl Iterator<Item = ThreadId> {
        let threads = &self.index.threads;
        ancestors(thread, |id| threads.get(&id)?.summary.parent)
    }

    fn is_below(&self, thread: ThreadId, is_source: impl Fn(ThreadId) -> bool) -> bool {
        self.above(thread)
            .any(|id| self.runs(id) && is_source(id) && self.are_in_reach(id, thread))
    }

    fn are_in_reach(&self, one: ThreadId, other: ThreadId) -> bool {
        let index = self.index;
        let both = index.threads.get(&one).zip(index.threads.get(&other));
        both.is_none_or(|(one, other)| placement::may_reach(&index.state, one.target, other.target))
    }

    fn may_have(&self, target: impl Into<ThreadTarget>) -> Result<()> {
        only_if(self.is_for(target.into()), NOT_FOR_IT)
    }

    fn may_reach(&self, thread: ThreadId) -> Result<()> {
        match self.index.threads.get(&thread) {
            Some(listed) if !self.is_for(listed.target) => Err(GatewayError::NoThread),
            _ => Ok(()),
        }
    }

    fn may_look_beside(&self, thread: ThreadId) -> Result<()> {
        only_if(self.runs(thread), NOT_ITS_OWN)?;
        self.may_reach(thread)
    }

    fn may_start(&self, start: &StartThread) -> Result<()> {
        self.may_have(start.target)?;
        let parent = start.parent.filter(|parent| self.runs(*parent));
        let parent = parent.and_then(|parent| self.index.threads.get(&parent));
        if parent.is_some_and(meh_link::api::Listed::is_hidden_automation) {
            return Err(GatewayError::Worker(UNATTENDED_NO_FANOUT.into()));
        }
        let state = &self.index.state;
        let is_beside = parent.is_none_or(|parent| {
            let is_beside = || placement::may_start_below(state, parent.target, start.target);
            parent.target == start.target || !parent.summary.is_sandboxed && is_beside()
        });
        let sender = start.sender.as_ref();
        let speaks_for_it = sender.is_none_or(|sender| Some(sender.thread) == start.parent);
        only_if(parent.is_some() && speaks_for_it, NOT_ITS_OWN)?;
        only_if(is_beside, NOT_BESIDE)
    }

    fn may_tell(&self, told: &worker_rpc::Thread) -> Result<()> {
        self.may_reach(told.thread)?;
        match &told.command {
            ThreadCommand::Stop => only_if(self.is_below(told.thread, |_| true), NOT_BELOW),
            ThreadCommand::AnswerAsThread { from, .. } => {
                let parent = self.above(told.thread).next();
                let is_its_parent = |id| id == from.thread && Some(id) == parent;
                only_if(self.is_below(told.thread, is_its_parent), NOT_ITS_PARENT)
            }
            ThreadCommand::RenameAsThread { from, .. } => {
                let is_its_own = told.thread == from.thread && self.runs(from.thread);
                let is_below = self.is_below(told.thread, |id| id == from.thread);
                only_if(is_its_own || is_below, NOT_BELOW)
            }
            ThreadCommand::ArchiveAsThread { from } => only_if(
                self.is_below(told.thread, |id| id == from.thread),
                NOT_BELOW,
            ),
            ThreadCommand::SetParent { parent: Some(from) } => {
                if self
                    .index
                    .threads
                    .get(&from.thread)
                    .is_some_and(meh_link::api::Listed::is_hidden_automation)
                {
                    return Err(GatewayError::Worker(UNATTENDED_NO_FANOUT.into()));
                }
                only_if(self.runs(from.thread), NOT_ITS_OWN)
            }
            ThreadCommand::Send { from, .. } => {
                let from = from.as_ref();
                let is_its_own = from.is_some_and(|from| self.runs(from.thread));
                only_if(is_its_own, NOT_ITS_OWN)?;
                let threads = &self.index.threads;
                if from
                    .and_then(|from| threads.get(&from.thread))
                    .is_some_and(meh_link::api::Listed::is_hidden_automation)
                {
                    return Err(GatewayError::Worker(UNATTENDED_NO_FANOUT.into()));
                }
                let from_sandboxed = from
                    .and_then(|from| threads.get(&from.thread))
                    .is_some_and(|listed| listed.summary.is_sandboxed);
                let to_sandboxed = threads
                    .get(&told.thread)
                    .is_some_and(|listed| listed.summary.is_sandboxed);
                only_if(!from_sandboxed || to_sandboxed, NOT_FOR_AGENTS)
            }
            _ => only_if(false, NOT_FOR_AGENTS),
        }
    }

    fn may_have_space(&self, space: SpaceId) -> Result<()> {
        let its = self.index.spaces.get(&space);
        only_if(
            its.is_some_and(|its| its.owner_device_id == self.device),
            NOT_ITS_SPACE,
        )
    }

    fn may_access_space(
        &self,
        caller_thread: ThreadId,
        space_id: SpaceId,
    ) -> Result<&meh_link::api::SpaceSummary> {
        self.may_have(ThreadTarget::Space(space_id))?;
        let Some(space) = self.index.spaces.get(&space_id) else {
            return Err(GatewayError::Worker(NO_SUCH_SPACE.into()));
        };
        only_if(!space.deleting, SPACE_DELETING)?;
        if caller_thread == space.thread_id {
            let is_owner = space.owner_device_id == self.device
                && self.index.threads.get(&caller_thread).is_none_or(|listed| {
                    listed.worker == self.device && listed.target == ThreadTarget::Space(space_id)
                });
            only_if(is_owner, NOT_A_SPACE_THREAD)?;
            return Ok(space);
        }
        let Some(listed) = self.index.threads.get(&caller_thread) else {
            return Err(GatewayError::Worker(NOT_A_SPACE_THREAD.into()));
        };
        only_if(listed.worker == self.device, NOT_ITS_OWN)?;
        self.may_reach(caller_thread)?;
        let in_same_group = placement::may_reach(
            &self.index.state,
            ThreadTarget::Space(space_id),
            listed.target,
        );
        let has_space_ancestor = self.above(caller_thread).any(|id| id == space.thread_id);
        let owned_by_space = listed
            .automation
            .is_some_and(|its| its.owner == ThreadTarget::Space(space_id));
        only_if(
            in_same_group && (has_space_ancestor || owned_by_space),
            NOT_A_SPACE_THREAD,
        )?;
        Ok(space)
    }

    fn may_update_space_from(
        &self,
        caller_thread: ThreadId,
        space_id: SpaceId,
    ) -> Result<&meh_link::api::SpaceSummary> {
        let space = self.may_access_space(caller_thread, space_id)?;
        if let Some(listed) = self.index.threads.get(&caller_thread) {
            only_if(!listed.is_hidden_automation(), UNATTENDED_NO_SPACE_UPDATE)?;
            only_if(!listed.summary.is_sandboxed, SANDBOXED_NO_SPACE_UPDATE)?;
        }
        Ok(space)
    }

    fn may_update_space(&self, asked: &worker_rpc::UpdateSpace) -> Result<()> {
        let space = self.may_update_space_from(asked.thread, asked.space)?;
        meh_link::api::spaces::valid_links(
            &self.index.state,
            space.group.as_ref(),
            &asked.link_projects,
        )
        .map_err(|why| GatewayError::Worker(why.to_string().into()))
    }

    fn may_speak_for_artifact_thread(&self, thread: ThreadId) -> Result<()> {
        only_if(self.runs(thread), NOT_ITS_OWN)?;
        let Some(listed) = self.index.threads.get(&thread) else {
            return Err(GatewayError::NoThread);
        };
        match listed.target {
            ThreadTarget::Space(space) => {
                self.may_have_space(space)?;
                let deleting = self
                    .index
                    .spaces
                    .get(&space)
                    .is_some_and(|its| its.deleting);
                only_if(!deleting, SPACE_DELETING)
            }
            _ => self.may_reach(thread),
        }
    }

    fn accessible_artifact_scopes(&self, thread: ThreadId) -> BTreeSet<ArtifactScope> {
        let candidate = meh_link::api::artifacts::thread_artifact_scopes(self.index, thread);
        let mut allowed: BTreeSet<ArtifactScope> =
            candidate
                .into_iter()
                .filter(|scope| match *scope {
                    ArtifactScope::Thread(id) => id == thread,
                    ArtifactScope::Project(project) => {
                        let via_owned_space = self
                            .index
                            .threads
                            .get(&thread)
                            .and_then(|listed| listed.target.space())
                            .is_none_or(|space| {
                                self.index.spaces.get(&space).is_some_and(|s| {
                                    s.owner_device_id == self.device && !s.deleting
                                })
                            });
                        via_owned_space && self.is_for(ThreadTarget::Project(project))
                    }
                    ArtifactScope::Space(space) => {
                        let directly_owned =
                            self.index
                                .threads
                                .get(&thread)
                                .is_some_and(|listed| listed.target == ThreadTarget::Space(space))
                                && self.index.spaces.get(&space).is_some_and(|s| {
                                    s.owner_device_id == self.device && !s.deleting
                                });
                        directly_owned || self.may_access_space(thread, space).is_ok()
                    }
                    ArtifactScope::Global => false,
                })
                .collect();
        let worker_knows_global = self
            .index
            .workers
            .get(&self.device)
            .is_some_and(|info| info.threads.knows_global_artifacts);
        let device_ungrouped = self
            .index
            .state
            .devices
            .get(&self.device)
            .is_some_and(|device| device.group.is_none());
        let thread_unsandboxed = self.index.threads.get(&thread).is_some_and(|listed| {
            !listed.summary.is_sandboxed
                && self
                    .index
                    .state
                    .group_of(listed.target)
                    .is_some_and(Option::is_none)
        });
        if worker_knows_global && device_ungrouped && thread_unsandboxed {
            allowed.insert(ArtifactScope::Global);
        }
        allowed
    }

    fn may_access_artifact_scope(&self, thread: ThreadId, scope: ArtifactScope) -> Result<()> {
        self.may_speak_for_artifact_thread(thread)?;
        let allowed = self.accessible_artifact_scopes(thread);
        only_if(allowed.contains(&scope), ARTIFACT_OUT_OF_SCOPE)
    }

    fn may_manage_automations(&self, thread: ThreadId, owner: ThreadTarget) -> Result<()> {
        only_if(self.index.state.advanced.automations, AUTOMATIONS_DISABLED)?;
        only_if(self.runs(thread), NOT_ITS_OWN)?;
        let Some(listed) = self.index.threads.get(&thread) else {
            return Err(GatewayError::NoThread);
        };
        if listed.automation.is_some() || listed.summary.parent.is_some() {
            return Err(GatewayError::Worker(NOT_AN_AUTOMATION_COORDINATOR.into()));
        }
        match owner {
            ThreadTarget::Space(space) => self.may_access_space(thread, space).map(|_| ()),
            ThreadTarget::Project(_) | ThreadTarget::Chat(_) => {
                only_if(listed.target == owner, NOT_AN_AUTOMATION_COORDINATOR)?;
                self.may_have(owner)
            }
        }
    }

    fn may_report_automation_run(
        &self,
        thread: ThreadId,
        automation: meh_proto::id::AutomationId,
        run: meh_proto::id::AutomationRunId,
    ) -> Result<()> {
        only_if(self.index.state.advanced.automations, AUTOMATIONS_DISABLED)?;
        only_if(self.runs(thread), NOT_ITS_OWN)?;
        let Some(listed) = self.index.threads.get(&thread) else {
            return Err(GatewayError::NoThread);
        };
        let matches = listed
            .automation
            .is_some_and(|its| its.id == automation && its.run == run && !its.promoted);
        only_if(matches, NOT_AN_AUTOMATION_RUN)
    }

    fn may_access_existing_artifact(
        &self,
        thread: ThreadId,
        artifact: ArtifactId,
    ) -> Result<ArtifactScope> {
        self.may_speak_for_artifact_thread(thread)?;
        let summary = self
            .index
            .artifacts
            .get(&artifact)
            .ok_or_else(|| GatewayError::Worker(ARTIFACT_NOT_FOUND.into()))?;
        let allowed = self.accessible_artifact_scopes(thread);
        only_if(allowed.contains(&summary.scope), ARTIFACT_OUT_OF_SCOPE)?;
        Ok(summary.scope)
    }

    fn is_hidden_automation_thread(&self, thread: ThreadId) -> bool {
        self.index
            .threads
            .get(&thread)
            .is_some_and(meh_link::api::Listed::is_hidden_automation)
    }

    fn may_promote_artifact(
        &self,
        thread: ThreadId,
        artifact: ArtifactId,
        from: ArtifactScope,
        target: ArtifactScope,
    ) -> Result<()> {
        if target == ArtifactScope::Global {
            only_if(
                !self.is_hidden_automation_thread(thread),
                PROMOTE_NOT_ALLOWED,
            )?;
            let is_tainted = self
                .index
                .artifacts
                .get(&artifact)
                .is_none_or(|summary| summary.is_sandboxed);
            only_if(!is_tainted, PROMOTE_NOT_ALLOWED)?;
        }
        if from == target {
            return Ok(());
        }
        let allowed = self.accessible_artifact_scopes(thread);
        only_if(allowed.contains(&target), ARTIFACT_OUT_OF_SCOPE)?;
        let valid_step = match (from, target) {
            (ArtifactScope::Thread(owner), ArtifactScope::Project(project)) => self
                .index
                .threads
                .get(&owner)
                .is_some_and(|t| t.target == ThreadTarget::Project(project)),
            (ArtifactScope::Thread(owner), ArtifactScope::Space(space)) => {
                self.may_access_space(owner, space).is_ok()
            }
            (ArtifactScope::Space(space), ArtifactScope::Project(project)) => self
                .index
                .spaces
                .get(&space)
                .is_some_and(|s| s.linked_projects.contains(&project)),
            (
                ArtifactScope::Thread(_) | ArtifactScope::Space(_) | ArtifactScope::Project(_),
                ArtifactScope::Global,
            ) => true,
            _ => false,
        };
        only_if(valid_step, PROMOTE_NOT_ALLOWED)
    }

    fn may_create_artifact(&self, request: &CreateArtifactRequest) -> Result<()> {
        if request.scope == ArtifactScope::Global
            && self.is_hidden_automation_thread(request.thread)
        {
            return Err(GatewayError::Worker(ARTIFACT_OUT_OF_SCOPE.into()));
        }
        self.may_access_artifact_scope(request.thread, request.scope)
    }

    fn may_edit_artifact(&self, request: &EditArtifactRequest) -> Result<()> {
        let scope = self.may_access_existing_artifact(request.thread, request.artifact)?;
        if scope == ArtifactScope::Global && self.is_hidden_automation_thread(request.thread) {
            return Err(GatewayError::Worker(ARTIFACT_OUT_OF_SCOPE.into()));
        }
        Ok(())
    }

    fn may_read_artifact(&self, request: &WorkerReadArtifactRequest) -> Result<()> {
        self.may_access_existing_artifact(request.thread, request.artifact)?;
        Ok(())
    }

    fn may_mutate_artifact_state(&self, request: &WorkerMutateArtifactStateRequest) -> Result<()> {
        self.may_access_existing_artifact(request.thread, request.artifact)?;
        Ok(())
    }

    fn may_list_artifacts(&self, request: &WorkerListArtifactsRequest) -> Result<()> {
        self.may_speak_for_artifact_thread(request.thread)?;
        if let Some(scope) = request.scope {
            let allowed = self.accessible_artifact_scopes(request.thread);
            only_if(allowed.contains(&scope), ARTIFACT_OUT_OF_SCOPE)?;
        }
        Ok(())
    }

    fn may_manage_artifact(&self, request: &WorkerManageArtifactRequest) -> Result<()> {
        let current_scope = self.may_access_existing_artifact(request.thread, request.artifact)?;
        if current_scope == ArtifactScope::Global
            && self.is_hidden_automation_thread(request.thread)
        {
            return Err(GatewayError::Worker(ARTIFACT_OUT_OF_SCOPE.into()));
        }
        if let ManageArtifactAction::Promote { target } = request.action {
            self.may_promote_artifact(request.thread, request.artifact, current_scope, target)?;
        }
        Ok(())
    }

    fn may_ask(&self, what: &WorkerRequest) -> Result<()> {
        match what {
            WorkerRequest::Computers(its) => self.may_have(its.target),
            WorkerRequest::Profiles(its) => self.may_have(its.target),
            WorkerRequest::Projects(its) => self.may_have(its.target),
            WorkerRequest::Threads(its) => self.may_have(its.target),
            WorkerRequest::Search(its) => match (its.search.target(), its.in_group_of) {
                (Some(target), None) => self.may_have(target),
                (None, Some(group_of)) => self.may_have(group_of),
                (Some(target), Some(group_of)) => {
                    self.may_have(group_of)?;
                    only_if(
                        placement::may_reach(&self.index.state, group_of, target),
                        NOT_FOR_IT,
                    )?;
                    self.may_have(target)
                }
                (None, None) => only_if(false, NOT_FOR_IT),
            },
            WorkerRequest::Start(its) => self.may_start(&its.start),
            WorkerRequest::Thread(its) => self.may_tell(its),
            WorkerRequest::TryExtension(its) => self.may_look_beside(its.thread),
            WorkerRequest::ReadPanel(its) => self.may_look_beside(its.thread),
            WorkerRequest::Pushed(its) => self.may_look_beside(its.thread),
            WorkerRequest::Permission(its) => self.may_look_beside(its.thread),
            WorkerRequest::ReadSettings(its) => self.may_look_beside(its.thread),
            WorkerRequest::Describe(its) => self.may_reach(its.thread),
            WorkerRequest::Commits(its) => self.may_reach(its.thread),
            WorkerRequest::Finished(its) => {
                let news = &its.finished;
                let index = self.index;
                let is_known = index.threads.contains_key(&news.thread);
                only_if(!is_known || self.runs(news.thread), NOT_ITS_OWN)?;
                let from = news.from_target().map_err(RpcError::from)?;
                let both = from.zip(index.threads.get(&news.parent));
                let said_where = both.is_none_or(|(from, parent)| {
                    placement::may_reach(&index.state, from, parent.target)
                });
                let its = index.threads.get(&news.thread);
                let is_below = its.is_none_or(|its| its.summary.parent == Some(news.parent));
                if !is_below || !said_where || !self.are_in_reach(news.thread, news.parent) {
                    return Err(GatewayError::NoThread);
                }
                self.may_reach(news.parent)
            }
            WorkerRequest::SpaceMemory(its) => self.may_have_space(its.space),
            WorkerRequest::ReadSpaceContext(its) => {
                self.may_access_space(its.thread, its.space).map(|_| ())
            }
            WorkerRequest::ReadSpaceFile(its) => {
                self.may_access_space(its.thread, its.space).map(|_| ())
            }
            WorkerRequest::UpdateSpace(its) => self.may_update_space(its),
            WorkerRequest::CreateArtifact(its) => self.may_create_artifact(&its.request),
            WorkerRequest::EditArtifact(its) => self.may_edit_artifact(&its.request),
            WorkerRequest::ReadArtifact(its) => self.may_read_artifact(&its.request),
            WorkerRequest::MutateArtifactState(its) => self.may_mutate_artifact_state(&its.request),
            WorkerRequest::ListArtifacts(its) => self.may_list_artifacts(&its.request),
            WorkerRequest::ManageArtifact(its) => self.may_manage_artifact(&its.request),
            WorkerRequest::ListAutomations(its) => {
                self.may_manage_automations(its.thread, its.owner)
            }
            WorkerRequest::ProposeCreateAutomation(its) => {
                self.may_manage_automations(its.thread, its.request.owner)
            }
            WorkerRequest::ProposeUpdateAutomation(its) => {
                let Some(summary) = self.index.automations.get(&its.automation) else {
                    return Err(GatewayError::Worker(NO_SUCH_AUTOMATION.into()));
                };
                self.may_manage_automations(its.thread, summary.owner)
            }
            WorkerRequest::ReportAutomationRun(its) => {
                self.may_report_automation_run(its.thread, its.automation, its.run)
            }
            WorkerRequest::EvalArtifact(its) => {
                let scope =
                    self.may_access_existing_artifact(its.request.thread, its.request.artifact)?;
                if scope == ArtifactScope::Global
                    && self.is_hidden_automation_thread(its.request.thread)
                {
                    return Err(GatewayError::Worker(ARTIFACT_OUT_OF_SCOPE.into()));
                }
                Ok(())
            }
            WorkerRequest::Pr(_)
            | WorkerRequest::OpenPr(_)
            | WorkerRequest::ChangePr(_)
            | WorkerRequest::WantSkill(_)
            | WorkerRequest::GitHubToken(_)
            | WorkerRequest::TurnsUsed(_)
            | WorkerRequest::Mismatches(_)
            | WorkerRequest::Measured(_) => Ok(()),
        }
    }
}

pub fn may_ask(index: &Index, device: DeviceId, what: &WorkerRequest) -> Result<()> {
    Rights { index, device }.may_ask(what)
}

pub fn may_get(index: &Index, device: DeviceId, of: ThreadId) -> Result<()> {
    Rights { index, device }.may_reach(of)
}

pub fn accessible_scopes(
    index: &Index,
    device: DeviceId,
    thread: ThreadId,
) -> BTreeSet<ArtifactScope> {
    Rights { index, device }.accessible_artifact_scopes(thread)
}

pub(super) fn may_create_artifact(
    index: &Index,
    device: DeviceId,
    request: &CreateArtifactRequest,
) -> Result<()> {
    Rights { index, device }.may_create_artifact(request)
}

pub(super) fn may_edit_artifact(
    index: &Index,
    device: DeviceId,
    request: &EditArtifactRequest,
) -> Result<()> {
    Rights { index, device }.may_edit_artifact(request)
}

pub(super) fn may_read_artifact(
    index: &Index,
    device: DeviceId,
    request: &WorkerReadArtifactRequest,
) -> Result<()> {
    Rights { index, device }.may_read_artifact(request)
}

pub(super) fn may_mutate_artifact_state(
    index: &Index,
    device: DeviceId,
    request: &WorkerMutateArtifactStateRequest,
) -> Result<()> {
    Rights { index, device }.may_mutate_artifact_state(request)
}

pub(super) fn may_list_artifacts(
    index: &Index,
    device: DeviceId,
    request: &WorkerListArtifactsRequest,
) -> Result<()> {
    Rights { index, device }.may_list_artifacts(request)
}

pub(super) fn may_manage_artifact(
    index: &Index,
    device: DeviceId,
    request: &WorkerManageArtifactRequest,
) -> Result<()> {
    Rights { index, device }.may_manage_artifact(request)
}

pub(crate) fn may_access_space(
    index: &Index,
    device: DeviceId,
    thread: ThreadId,
    space: SpaceId,
) -> Result<()> {
    Rights { index, device }
        .may_access_space(thread, space)
        .map(|_| ())
}

pub(crate) fn may_update_space(
    index: &Index,
    device: DeviceId,
    thread: ThreadId,
    space: SpaceId,
) -> Result<()> {
    Rights { index, device }
        .may_update_space_from(thread, space)
        .map(|_| ())
}

pub(crate) fn may_access_existing_artifact(
    index: &Index,
    device: DeviceId,
    thread: ThreadId,
    artifact: ArtifactId,
) -> Result<ArtifactScope> {
    Rights { index, device }.may_access_existing_artifact(thread, artifact)
}
