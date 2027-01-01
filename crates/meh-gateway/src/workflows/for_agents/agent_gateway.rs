use crate::{
    Gateway, GatewayError, Keep, Result, View, While,
    components::{
        artifacts, connectors, exports, github, skills, spaces,
        threads::{self, has_heard_from_all},
        usage,
    },
    log_error, now_ms,
    shared::api::{LINKS_AGAIN_WITHIN, comes_back, where_it_runs},
    workflows::{
        events, notifications, permissions, reports, settings_areas,
        spaces::{
            read_space_context_for_agent, read_space_file_for_agent, takes_snapshot,
            update_space_for_agent,
        },
        threads::{
            GIVES_UP_AFTER, Sent, adopt_thread, passes, searches_in_group, send_or_queue, starts,
            stays_open_at_the_gateway, waits_for_a_check,
        },
        views::{reads_panel, tries_extension},
    },
};
use axum::body::Body;
use meh_daemon_common::{mcp::Refusal, thread_validation::ThreadValidationError};
use meh_link::{
    api::{
        Commits, GatewayRequest, Index, News, PutAway, StartThread, ThreadCommand,
        events::{AvailableEvent, JoinedSubscription},
        file_transfer::FileBundle,
        files::{About, GetEnclosed},
        gateway_rpc,
        permissions::PermissionAnswer,
        spaces::{SpaceContext, SpaceFileText, SpaceMemorySnapshot, UpdatedSpace},
        threads::SearchThreads,
        worker_rpc,
    },
    rpc::{RpcError, RpcErrorKind, RpcResult},
    search::Searched,
    shared::{AskedFor, SkillOrigin, ToolOwner, Where},
};
use meh_proto::{
    cached::Cached,
    content::Block,
    event::Sender,
    extension::Tried,
    id::{DeviceId, MessageId, QuestionId, SpaceId, ThreadId},
    pr::{NewPr, PrChange, PrDetail, PrId},
    thread::ThreadTarget,
};
use std::time::Duration;

pub struct AgentGateway {
    gateway: Gateway,
    device: DeviceId,
}

fn without_links(content: Vec<Block>) -> Vec<Block> {
    let is_kept = |block: &Block| !matches!(block, Block::ResourceLink { .. });
    content.into_iter().filter(is_kept).collect()
}

impl AgentGateway {
    pub fn new(gateway: Gateway, device: DeviceId) -> Self {
        Self { gateway, device }
    }

    pub fn gateway(&self) -> &Gateway {
        &self.gateway
    }

    pub async fn create_artifact(
        &self,
        req: &meh_link::api::artifacts::CreateArtifactRequest,
        authorize: impl Fn(&Index) -> Result<()>,
    ) -> Result<meh_link::api::artifacts::CreateArtifactReply> {
        crate::workflows::artifacts::create(&self.gateway, self.device, req, authorize).await
    }

    pub async fn edit_artifact(
        &self,
        req: &meh_link::api::artifacts::EditArtifactRequest,
        authorize: impl FnOnce(&Index) -> Result<()>,
    ) -> Result<meh_link::api::artifacts::EditArtifactReply> {
        artifacts::edit_for_worker(&self.gateway, self.device, req, authorize).await
    }

    pub async fn read_artifact(
        &self,
        req: &meh_link::api::artifacts::WorkerReadArtifactRequest,
        authorize: impl FnOnce(&Index) -> Result<()>,
    ) -> Result<meh_link::api::artifacts::WorkerReadArtifactReply> {
        artifacts::read_for_worker(&self.gateway, self.device, req, authorize).await
    }

    pub async fn mutate_artifact_state(
        &self,
        req: &meh_link::api::artifacts::WorkerMutateArtifactStateRequest,
        authorize: impl FnOnce(&Index) -> Result<()>,
    ) -> Result<meh_proto::artifact::StateMutationOutcome> {
        artifacts::mutate_state_for_worker(&self.gateway, self.device, req, authorize).await
    }

    pub fn list_artifacts(
        &self,
        req: &meh_link::api::artifacts::WorkerListArtifactsRequest,
        authorize: impl FnOnce(&Index) -> Result<std::collections::BTreeSet<meh_proto::id::ArtifactId>>,
    ) -> Result<Vec<meh_proto::artifact::ArtifactSummary>> {
        artifacts::list_for_worker(&self.gateway, req, authorize)
    }

    pub async fn manage_artifact(
        &self,
        req: &meh_link::api::artifacts::WorkerManageArtifactRequest,
        authorize: impl FnOnce(&Index) -> Result<()>,
    ) -> Result<meh_proto::artifact::ArtifactSummary> {
        artifacts::manage_for_worker(&self.gateway, self.device, req, authorize).await
    }

    pub async fn eval_artifact(
        &self,
        req: &meh_link::api::artifacts::WorkerEvalArtifactRequest,
        authorize: impl FnOnce(&Index) -> Result<()>,
    ) -> Result<meh_link::api::artifacts::EvalArtifactOutcome> {
        artifacts::eval_for_worker(&self.gateway, req, authorize).await
    }

    pub fn device(&self) -> DeviceId {
        self.device
    }

    pub fn read<T>(&self, reads: impl FnOnce(&Index) -> T) -> T {
        let Self { gateway, .. } = self;
        gateway.with(|core| reads(core.view().index()))
    }

    pub async fn start_below(
        &self,
        start: StartThread,
        from: Option<Commits>,
        parcel: Option<FileBundle>,
    ) -> Result<DeviceId> {
        let Self { gateway, device } = self;
        let by = gateway.admits_worker(*device)?;
        let content = match start.on == (Where::Computer { id: *device }) {
            true => start.content,
            false => without_links(start.content),
        };
        let start = StartThread {
            content,
            habitat: None,
            ..start
        };
        let did = format!("started subthread {}", start.id);
        let noted = gateway.with(|core| core.note(by.device(), &[did]));
        log_error("couldn't write the audit log", noted);
        let is_checked = |view: &View| waits_for_a_check(view, &start);
        comes_back(gateway, LINKS_AGAIN_WITHIN, is_checked).await;
        starts(gateway, None, start, from, parcel).await
    }

    pub async fn send_message(
        &self,
        thread: ThreadId,
        id: Option<MessageId>,
        content: Vec<Block>,
        from: Option<Sender>,
        parcel: Option<FileBundle>,
    ) -> Result<Option<PutAway>> {
        let Self { gateway, device } = self;
        let sent = Sent {
            id: id.unwrap_or_else(|| MessageId::made_at(now_ms())),
            content: without_links(content),
            from,
            artifact: None,
            asked_by: Some(*device),
            seen: None,
            reply_to: None,
        };
        send_or_queue(gateway, None, thread, sent, parcel).await
    }

    pub async fn stop_thread(&self, thread: ThreadId) -> Result<Option<PutAway>> {
        passes(&self.gateway, thread, ThreadCommand::Stop).await
    }

    pub async fn answer_question(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        from: Sender,
    ) -> Result<Option<PutAway>> {
        let Self { gateway, .. } = self;
        let is_answered = self.read(|index| {
            let mut held = threads::waiting_answers(index, thread).iter();
            held.any(|its| its.question == question && threads::may_go(index, its))
        });
        if is_answered {
            return Err(RpcError::from(ThreadValidationError::NoQuestion).into());
        }
        let command = ThreadCommand::AnswerAsThread {
            question,
            answer,
            from,
        };
        passes(gateway, thread, command).await
    }

    pub async fn rename_thread(
        &self,
        thread: ThreadId,
        title: String,
        from: Sender,
    ) -> Result<Option<PutAway>> {
        let is_a_space = self.gateway.with(|core| {
            core.view()
                .index()
                .threads
                .get(&thread)
                .is_some_and(|its| its.target.space().is_some())
        });
        if is_a_space {
            return Err(RpcError::from("rename the space instead").into());
        }
        let command = ThreadCommand::RenameAsThread { title, from };
        passes(&self.gateway, thread, command).await
    }

    pub async fn archive_thread(&self, thread: ThreadId, from: Sender) -> Result<Option<PutAway>> {
        let Self { gateway, .. } = self;
        let why = gateway.with(|core| stays_open_at_the_gateway(&core.view(), thread));
        if let Some(why) = why {
            return Err(RpcError::from(ThreadValidationError::StaysOpen(why)).into());
        }
        passes(gateway, thread, ThreadCommand::ArchiveAsThread { from }).await
    }

    pub fn adopt_thread(&self, thread: ThreadId, coordinator: Sender) -> Result<()> {
        let Self { gateway, device } = self;
        let by = gateway.admits_worker(*device)?;
        gateway.with(|core| adopt_thread(core, by.device(), thread, coordinator))
    }

    pub async fn describe_thread(&self, asked: gateway_rpc::Describe) -> RpcResult {
        self.relay(asked.thread, asked).await
    }

    pub async fn commits_of(&self, asked: gateway_rpc::Commits) -> RpcResult {
        self.relay(asked.thread, asked).await
    }

    pub async fn tell_parent(&self, news: gateway_rpc::Finished) -> RpcResult {
        self.relay(news.finished.parent, news).await
    }

    async fn relay(&self, thread: ThreadId, what: impl Into<GatewayRequest>) -> RpcResult {
        let Self { gateway, .. } = self;
        let device = gateway.with(|core| {
            let view = core.view();
            where_it_runs(&view, thread).map_err(|gone| {
                let why = if spaces::not_begun(view.index(), thread).is_some() {
                    "nobody has written to that space yet"
                } else if !has_heard_from_all(view.index()) {
                    "a device that may have that thread hasn't linked yet"
                } else {
                    return gone.into();
                };
                RpcError::new(RpcErrorKind::Unreachable, why)
            })
        })?;
        let told = gateway.ask_device(None, device, None, what.into(), GIVES_UP_AFTER);
        Ok(told.await?)
    }

    pub async fn enclosed(&self, asked: GetEnclosed) -> Result<(About, Body)> {
        threads::enclosed(&self.gateway, asked).await
    }

    pub async fn search(
        &self,
        search: &SearchThreads,
        in_group_of: Option<ThreadTarget>,
    ) -> Result<Searched> {
        let Self { gateway, device } = self;
        let by = gateway.admits_worker(*device)?;
        let mut answers = searches_in_group(gateway, &by.into(), search, in_group_of);
        let mut searched = Searched::default();
        while let Some(results) = answers.recv().await {
            searched.take(results);
        }
        Ok(searched)
    }

    pub async fn try_extension(&self, thread: ThreadId, folder: String) -> Result<Tried> {
        let Self { gateway, device } = self;
        let by = gateway.admits_worker(*device)?;
        tries_extension(gateway.clone(), by, thread, folder).await
    }

    pub async fn ask_permission(&self, asked: worker_rpc::Permission) -> Result<PermissionAnswer> {
        permissions::ask(&self.gateway, asked).await
    }

    pub fn read_settings(&self, thread: ThreadId, about: &str) -> Result<String> {
        let Self { gateway, .. } = self;
        gateway.with(|core| settings_areas::read(&core.view(), thread, about))
    }

    pub async fn read_panel(&self, thread: ThreadId, panel: String) -> Result<String> {
        let Self { gateway, device } = self;
        let by = gateway.admits_worker(*device)?;
        reads_panel(gateway.clone(), by, thread, panel).await
    }

    pub async fn pull_request(&self, id: &PrId, at_most: Duration) -> Result<Cached<PrDetail>> {
        github::that_a_device_asks_for(&self.gateway, self.device, id, at_most).await
    }

    pub async fn open_pull_request(&self, new: NewPr) -> Result<Cached<PrDetail>> {
        github::open(&self.gateway, self.device, new).await
    }

    pub fn has_pushed(&self, repository: &str, branch: &str) -> Result<()> {
        github::has_pushed(&self.gateway, self.device, repository, branch)
    }

    pub async fn change_pull_request(
        &self,
        id: &PrId,
        change: PrChange,
    ) -> Result<Cached<PrDetail>> {
        github::change(&self.gateway, self.device, id, change).await
    }

    pub async fn wait_for_thread(&self, thread: ThreadId) {
        connectors::until_its_listed(&self.gateway, thread).await;
    }

    pub fn read_for_its_thread<T>(
        &self,
        thread: ThreadId,
        reads: impl FnOnce(&Index, ThreadTarget) -> T,
    ) -> Result<T> {
        let Self { gateway, device } = self;
        gateway.with(|core| {
            let view = core.view();
            let target = connectors::runs_there(&view, *device, thread);
            let target = target.map_err(|why| GatewayError::Worker(why.into()))?;
            Ok(reads(view.index(), target))
        })
    }

    pub async fn find_connector_skill(
        &self,
        whose: ToolOwner,
        uri: &str,
    ) -> Result<std::result::Result<bool, Refusal>> {
        let Self { gateway, .. } = self;
        let found = connectors::looks_up_a_skill(gateway, whose, uri).await;
        if matches!(found, Ok(true)) {
            skills::follows_a_connector(gateway, whose)?;
        }
        Ok(found)
    }

    pub fn note_wanted_skill(&self, from: SkillOrigin, which: &str) -> Result<AskedFor> {
        let Self { gateway, .. } = self;
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                let now_ms = step.now_ms();
                step.edit(|state| Ok(state.asks_for_skill(from, which, now_ms)))
            })
        })
    }

    pub fn record_turns(&self, its: &worker_rpc::TurnsUsed) -> Result<u64> {
        let Self { gateway, device } = self;
        let (book, wanted) = gateway.with(|core| {
            let view = core.view();
            let wanted = its
                .turns
                .iter()
                .filter(|turn| exports::wants(&view.index().state, turn));
            let wanted: Vec<_> = wanted.cloned().collect();
            (view.mine::<usage::Book>().clone(), wanted)
        });
        let new = book.not_yet(wanted)?;
        if !new.is_empty() {
            gateway.with(|core| {
                core.save(While::ItsTheGateway, Keep::Soon, |step| {
                    exports::turns_ended(step, &new)
                })?;
                exports::there_is_more(&mut core.view());
                Result::Ok(())
            })?;
        }
        let before = book.version();
        let had = book.take(*device, &its.ledger, &its.turns)?;
        let version = book.version();
        if version != before {
            gateway.with(|core| {
                let mut view = core.view();
                if view.index().usage_version != version {
                    view.show(News::Usage {
                        usage_version: version,
                    });
                }
            });
        }
        Ok(had)
    }

    pub fn record_mismatches(&self, its: worker_rpc::Mismatches) -> Result<u64> {
        let Self { gateway, device } = self;
        gateway.with(|core| notifications::found_on(core, *device, its))
    }

    pub fn take_space_memory(&self, space: SpaceId, its: SpaceMemorySnapshot) -> Result<()> {
        takes_snapshot(&self.gateway, self.device, space, its)
    }

    pub async fn read_space_context(
        &self,
        asked: worker_rpc::ReadSpaceContext,
    ) -> Result<SpaceContext> {
        read_space_context_for_agent(&self.gateway, self.device, asked).await
    }

    pub async fn read_space_file(&self, asked: worker_rpc::ReadSpaceFile) -> Result<SpaceFileText> {
        read_space_file_for_agent(&self.gateway, self.device, asked).await
    }

    pub async fn update_space(&self, asked: worker_rpc::UpdateSpace) -> Result<UpdatedSpace> {
        update_space_for_agent(&self.gateway, self.device, asked).await
    }

    pub fn record_measurements(&self, its: &worker_rpc::Measured) -> Result<()> {
        let Self { gateway, device } = self;
        gateway.with(|core| reports::has_measured(core, *device, its))
    }

    pub fn list_automations(
        &self,
        owner: ThreadTarget,
    ) -> Result<Vec<meh_link::api::automations::AutomationDetail>> {
        self.gateway
            .with(|core| crate::workflows::automations::list_for_agent(core, owner))
    }

    pub async fn propose_create_automation(
        &self,
        thread: ThreadId,
        call: String,
        input: meh_link::api::automations::CreateAutomationInput,
    ) -> Result<meh_link::api::permissions::PermissionAnswer> {
        crate::workflows::automations::check_create(&self.gateway, &input).await?;
        self.gateway.with(|core| {
            crate::workflows::automations::propose_create_for_agent(core, thread, call, input)
        })
    }

    pub async fn propose_update_automation(
        &self,
        thread: ThreadId,
        call: String,
        automation: meh_proto::id::AutomationId,
        patch: meh_link::api::automations::UpdateAutomationPatch,
    ) -> Result<meh_link::api::automations::AutomationUpdateOutcome> {
        crate::workflows::automations::check_update(&self.gateway, automation, &patch).await?;
        self.gateway.with(|core| {
            crate::workflows::automations::propose_update_for_agent(
                core, thread, call, automation, patch,
            )
        })
    }

    pub fn report_automation_run(
        &self,
        thread: ThreadId,
        automation: meh_proto::id::AutomationId,
        run: meh_proto::id::AutomationRunId,
        report: meh_link::api::automations::AutomationReportInput,
    ) -> Result<meh_link::api::automations::AutomationReportReply> {
        self.gateway.with(|core| {
            crate::workflows::automations::report_run_for_agent(
                core, thread, automation, run, report,
            )
        })
    }

    pub async fn list_events(&self, thread: ThreadId) -> Result<Vec<AvailableEvent>> {
        events::list(&self.gateway, self.device, thread).await
    }

    pub async fn subscribe_to_event(
        &self,
        asked: worker_rpc::SubscribeToEvent,
    ) -> Result<JoinedSubscription> {
        events::subscribe(&self.gateway, self.device, asked).await
    }
}
