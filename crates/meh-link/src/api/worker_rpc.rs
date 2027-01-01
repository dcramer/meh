use super::{
    Listed, StartThread, ThreadCommand, UsableProfile,
    artifacts::{
        CreateArtifactReply, CreateArtifactRequest, EditArtifactReply, EditArtifactRequest,
        EvalArtifactOutcome, WorkerEvalArtifactRequest, WorkerListArtifactsRequest,
        WorkerManageArtifactRequest, WorkerMutateArtifactStateRequest, WorkerReadArtifactReply,
        WorkerReadArtifactRequest,
    },
    file_transfer::FileBundle,
    gateway_rpc::{Commits, Describe, Finished},
    mismatches::NumberedMismatch,
    permissions::PermissionAnswer,
    skills::SkillIs,
    usage::TurnUsed,
};
use crate::{
    placement::Computer,
    rpc::{RpcRequest, requests},
    search,
    storage_usage::{CleanUp, HostStorage, ThreadStorage},
    system_load::{LoadSample, SystemLoad},
};
use meh_proto::{
    cached::Cached,
    compat_serde::PreserveUnknown,
    extension::Tried,
    id::{
        AutomationId, AutomationRunId, DeviceId, ProfileId, ProjectId, SpaceId, ThreadId, WaitId,
    },
    pr::{NewPr, PrChange, PrDetail, PrId},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownComputer {
    #[serde(flatten)]
    pub its: Computer,
    #[serde(default)]
    pub gone_ms: Option<u64>,
    #[serde(default)]
    pub streams_files: bool,
    #[serde(default)]
    pub starts_in_others: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownThread {
    #[serde(flatten)]
    pub listed: Listed,
    #[serde(default)]
    pub hears_once: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBeside {
    pub id: ProjectId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

requests! {
    #[serde(tag = "ask", rename_all = "snake_case")]
    pub enum WorkerRequest {
        Computers {
            #[serde(flatten)]
            target: ThreadTarget,
        } => Vec<KnownComputer>;
        Profiles {
            #[serde(flatten)]
            target: ThreadTarget,
            #[serde(default)]
            only: Option<ProfileId>,
        } => PreserveUnknown<Vec<UsableProfile>>;
        Projects {
            #[serde(flatten)]
            target: ThreadTarget,
        } => Vec<ProjectBeside>;
        Threads {
            #[serde(flatten)]
            target: ThreadTarget,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            only: Option<BTreeSet<ThreadId>>,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            in_its_group: bool,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            with_families: bool,
        } => BTreeMap<ThreadId, KnownThread>;
        Start {
            start: Box<StartThread>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            from: Option<super::Commits>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            parcel: Option<FileBundle>,
        } => DeviceId;
        Thread {
            thread: ThreadId,
            command: ThreadCommand,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            parcel: Option<FileBundle>,
        } => <ThreadCommand as RpcRequest>::Reply;
        Search {
            search: super::threads::SearchThreads,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            in_group_of: Option<ThreadTarget>,
        } => search::Searched;
        Pr { pr: PrId, at_most_ms: u64 } => Cached<PrDetail>;
        OpenPr { new: Box<NewPr> } => Cached<PrDetail>;
        Pushed {
            thread: ThreadId,
            repository: String,
            branch: String,
        } => ();
        ChangePr { pr: PrId, change: PrChange } => Cached<PrDetail>;
        WantSkill {
            thread: ThreadId,
            skill: String,
            #[serde(default)]
            was_found: bool,
        } => SkillIs;
        #[serde(rename = "github_token")]
        GitHubToken {} => ();
        TurnsUsed {
            ledger: String,
            turns: Vec<TurnUsed>,
        } => u64;
        Mismatches {
            found: Vec<NumberedMismatch>,
        } => u64;
        Measured {
            load: SystemLoad,
            moments: Vec<LoadSample>,
            memory: BTreeMap<ThreadId, u64>,
            #[serde(default)]
            cpu: Option<BTreeMap<ThreadId, u8>>,
            #[serde(default)]
            taken: Option<BTreeMap<ThreadId, ThreadStorage>>,
            #[serde(default)]
            own: Option<HostStorage>,
            #[serde(default)]
            cleaned: Option<Vec<CleanUp>>,
        } => ();
        TryExtension { thread: ThreadId, folder: String } => Tried;
        ReadPanel { thread: ThreadId, panel: String } => String;
        Permission {
            thread: ThreadId,
            #[serde(default)]
            call: String,
            change: String,
            #[serde(default)]
            with: serde_json::Value,
        } => PermissionAnswer;
        ReadSettings {
            thread: ThreadId,
            #[serde(default)]
            about: String,
        } => String;
        SpaceMemory {
            space: SpaceId,
            snapshot: super::spaces::SpaceMemorySnapshot,
        } => ();
        ReadSpaceContext {
            space: SpaceId,
            thread: ThreadId,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            memory_offset: Option<usize>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            memory_limit: Option<usize>,
        } => super::spaces::SpaceContext;
        ReadSpaceFile {
            space: SpaceId,
            thread: ThreadId,
            path: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            offset: Option<usize>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            limit: Option<usize>,
        } => super::spaces::SpaceFileText;
        UpdateSpace {
            space: SpaceId,
            thread: ThreadId,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            name: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            brief: Option<String>,
            #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
            link_projects: BTreeSet<ProjectId>,
            #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
            unlink_projects: BTreeSet<ProjectId>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            icon: Option<super::spaces::SpaceIconChange>,
        } => super::spaces::UpdatedSpace;
        CreateArtifact {
            request: Box<CreateArtifactRequest>,
        } => CreateArtifactReply;
        EditArtifact {
            request: Box<EditArtifactRequest>,
        } => EditArtifactReply;
        ReadArtifact {
            request: WorkerReadArtifactRequest,
        } => WorkerReadArtifactReply;
        MutateArtifactState {
            request: Box<WorkerMutateArtifactStateRequest>,
        } => meh_proto::artifact::StateMutationOutcome;
        ListArtifacts {
            request: WorkerListArtifactsRequest,
        } => Vec<meh_proto::artifact::ArtifactSummary>;
        ManageArtifact {
            request: WorkerManageArtifactRequest,
        } => meh_proto::artifact::ArtifactSummary;
        ListAutomations {
            thread: ThreadId,
            owner: ThreadTarget,
        } => Vec<super::automations::AutomationDetail>;
        ProposeCreateAutomation {
            thread: ThreadId,
            call: String,
            request: Box<super::automations::CreateAutomationInput>,
        } => PermissionAnswer;
        ProposeUpdateAutomation {
            thread: ThreadId,
            call: String,
            automation: AutomationId,
            patch: Box<super::automations::UpdateAutomationPatch>,
        } => super::automations::AutomationUpdateOutcome;
        ReportAutomationRun {
            thread: ThreadId,
            automation: AutomationId,
            run: AutomationRunId,
            report: Box<super::automations::AutomationReportInput>,
        } => super::automations::AutomationReportReply;
        EvalArtifact {
            request: Box<WorkerEvalArtifactRequest>,
        } => EvalArtifactOutcome;
        ListEvents {
            thread: ThreadId,
        } => Vec<super::events::AvailableEvent>;
        SubscribeToEvent {
            thread: ThreadId,
            wait: WaitId,
            until_ms: u64,
            connector: String,
            event: String,
            #[serde(default)]
            arguments: serde_json::Value,
        } => super::events::JoinedSubscription;
        Describe;
        Commits;
        Finished;
    }
}
