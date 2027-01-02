use crate::{
    keys,
    menu::Pick,
    panel::{
        self, Click,
        expanded_item::{Opens as OpensThing, ShownId},
        overview::Listing,
    },
    profiles::create,
    sign_ins::{BackFromChatGpt, ToAnAgent},
    skills,
    spaces::SpaceFormUpdate,
    usage::ShownBy,
};
use meh_client::{
    html_page, sidebar::Direction, theme::Theme, toasts::Kind as ToastKind, webview_inbound,
    webview_outbound::ConversationView,
};
use meh_link::{
    api::{Input, Scope, ScreenRef, notifications::PushRegistration},
    shared::{SkillOrigin, ToolOwner},
    trust_alert::TrustAlert,
};
use meh_phone_api::ServiceAction;
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::{
        ArtifactId, AutomationId, AutomationRunId, DeviceId, FileId, KeyId, ProfileId, ProjectId,
        QuestionId, ThreadId,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageOf {
    Html,
    Artifact,
    #[serde(untagged)]
    Thing(ShownId),
}

#[derive(Debug, Deserialize)]
pub struct Asked {
    #[serde(default, rename = "request_id")]
    pub id: Option<u64>,
    #[serde(flatten)]
    pub ask: Ask,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    Pair {
        link: String,
        #[serde(default)]
        code: String,
        name: String,
        model: String,
    },
    CancelPair,
    Mock {
        scenario: String,
        instant: bool,
    },
    Forget,
    InFront,
    InBack,
    MayNotify {
        on: bool,
    },
    NotifyFinished {
        on: bool,
    },
    RegisterPush {
        #[serde(default)]
        push: Option<PushRegistration>,
    },
    FallsAsleep,
    TurnScope {
        device: DeviceId,
        scope: Scope,
        on: bool,
    },
    SettleQuestion {
        device: DeviceId,
        question: TrustAlert,
    },
    SuspendDevice {
        device: DeviceId,
    },
    ResumeDevice {
        device: DeviceId,
    },
    RemoveDevice {
        device: DeviceId,
    },
    RenameDevice {
        device: DeviceId,
        name: String,
    },
    LookAgain,
    Refresh,
    SeeNotifications,
    ReadNotifications {
        ids: Vec<String>,
    },
    ClearNotifications {
        ids: Vec<String>,
    },
    DismissAutomationFindings {
        #[serde(default)]
        runs: Vec<AutomationRunId>,
        #[serde(default)]
        automation: Option<AutomationId>,
    },
    History {
        on: bool,
        #[serde(default)]
        security: bool,
    },
    TurnSecurity {
        entry: String,
    },
    OlderHistory,
    Zone {
        name: String,
        is_24_hour: bool,
    },
    Covered {
        on: bool,
    },
    ToastsVisible {
        on: bool,
        #[serde(default)]
        frozen: bool,
    },
    Toast {
        kind: ToastKind,
        what: String,
        #[serde(default)]
        more: Option<String>,
    },
    CloseToast {
        toast: u64,
    },
    Leaving,
    Lock,
    Unlock,
    ChooseLock {
        on: bool,
    },
    Theme {
        theme: Theme,
        dark: bool,
    },
    OtherThreads {
        open: bool,
    },
    FoldedSections {
        sections: Vec<String>,
    },
    SetConversationView {
        view: ConversationView,
    },
    ToggleThreadArtifacts {
        thread: ThreadId,
    },
    ToggleThreadArtifactsAll {
        thread: ThreadId,
    },
    OpenThreadArtifacts {
        thread: ThreadId,
    },
    CloseThreadArtifacts,
    ToastAction {
        id: u64,
    },
    Open {
        thread: ThreadId,
    },
    Close,
    Chose {
        #[serde(default)]
        thread: Option<ThreadId>,
    },
    PageSaid {
        said: Value,
        #[serde(default)]
        of: Option<PageOf>,
        #[serde(default)]
        attaching_new: bool,
        #[serde(default)]
        attaching_thread: bool,
    },
    PageCrashed {
        #[serde(default)]
        of: Option<PageOf>,
    },
    CopyMessage,
    ReplyToMessage {
        #[serde(default)]
        of: Option<PageOf>,
    },
    JumpTo {
        thread: ThreadId,
        seq: u64,
        #[serde(default)]
        words: Vec<String>,
    },
    JumpToReply {
        thread: ThreadId,
    },
    FindWords {
        thread: ThreadId,
        #[serde(default)]
        words: Option<String>,
    },
    FindStep {
        thread: ThreadId,
        older: bool,
    },
    Dismiss,
    OpenLink {
        url: String,
    },
    OpenPrompt {
        text: String,
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        attaching_new: bool,
    },
    Say {
        thread: ThreadId,
        text: String,
        #[serde(default)]
        files: Vec<FileId>,
    },
    Compose {
        #[serde(default)]
        project: Option<ProjectId>,
    },
    Continue {
        thread: ThreadId,
    },
    Pick {
        #[serde(default)]
        thread: Option<ThreadId>,
        pick: Pick,
    },
    FindChoices {
        #[serde(default)]
        thread: Option<ThreadId>,
        list: String,
        typed: String,
    },
    Start {
        project: ProjectId,
        text: String,
        #[serde(default)]
        files: Vec<FileId>,
    },
    Tell {
        thread: ThreadId,
        command: Does,
    },
    Answer {
        thread: ThreadId,
        #[serde(default)]
        question: Option<QuestionId>,
        text: String,
    },
    Served {
        path: String,
        #[serde(default)]
        of: Option<PageOf>,
        #[serde(default)]
        range: Option<String>,
    },
    Frame {
        path: String,
        #[serde(default)]
        of: Option<PageOf>,
        #[serde(default)]
        is_doc_nav: bool,
    },
    OpenArtifact {
        #[serde(default)]
        thread: Option<ThreadId>,
        artifact: ArtifactId,
    },
    MoveInSidebar {
        thread: ThreadId,
        direction: Direction,
    },
    DropInSidebar {
        thread: ThreadId,
        section: String,
        before: Option<ThreadId>,
    },
    DropOnSpace {
        thread: ThreadId,
        space: ThreadId,
    },
    ChangeArtifact {
        artifact: ArtifactId,
        command: ArtifactDoes,
    },
    CloseArtifact,
    ArtifactVisible {
        on: bool,
    },
    ArtifactResolveConflict {
        retry_mine: bool,
    },
    ArtifactReload,
    ArtifactStopEval,
    ArtifactResumeEval,
    ArtifactSnapshot {
        eval_id: String,
        #[serde(default)]
        png_base64: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    ArtifactRestoreVersion {
        version: u64,
        expected_version: u64,
        #[serde(default)]
        with_state_rev: Option<u64>,
    },
    ArtifactListVersions,
    ArtifactPreviewVersion {
        #[serde(default)]
        version: Option<u64>,
    },
    ArtifactReadSource,
    ArtifactExportHtml {
        #[serde(default)]
        include_state: bool,
    },
    ArtifactCompose {
        #[serde(default)]
        thread: Option<ThreadId>,
        artifact: ArtifactId,
        #[serde(default)]
        name: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        attaching_new: bool,
        #[serde(default)]
        attaching_thread: bool,
    },
    SendArtifactMessage {
        #[serde(default)]
        thread: Option<ThreadId>,
        artifact: ArtifactId,
        name: String,
        text: String,
        #[serde(default)]
        from_prompt: bool,
    },
    AnswerHtmlConfirmation {
        number: u64,
        yes: bool,
    },
    AnswerArtifactConfirmation {
        number: u64,
        yes: bool,
    },
    Jump {
        typed: String,
    },
    Draft {
        key: String,
        text: String,
        set: u64,
    },
    Attach {
        key: String,
        name: String,
        path: PathBuf,
        set: u64,
    },
    Detach {
        key: String,
        file: FileId,
    },
    ClearReply {
        key: String,
    },
    ClearArtifactOrigin {
        key: String,
    },
    Skills {
        #[serde(default)]
        thread: Option<ThreadId>,
        #[serde(default)]
        project: Option<ProjectId>,
        text: String,
        cursor: usize,
    },
    ReviewSkill {
        skill: skills::ToReview,
    },
    TurnSkillOn {
        skill: skills::ToReview,
        sum: String,
    },
    LeaveSkillOff {
        skill: skills::ToReview,
    },
    SetSkill {
        source: SkillOrigin,
        skill_id: String,
        on: bool,
        #[serde(default)]
        sum: Option<String>,
    },
    Usage {
        by: ShownBy,
        on: bool,
    },
    DeviceLoad {
        #[serde(default)]
        device: Option<DeviceId>,
    },
    RenameProfile {
        profile: ProfileId,
        name: String,
    },
    SuggestTitle {
        thread: ThreadId,
        #[serde(default)]
        current: Option<String>,
    },
    GroupProfile {
        profile: ProfileId,
        #[serde(default)]
        group: Option<String>,
    },
    SetProfileEnv {
        profile: ProfileId,
        name: String,
        #[serde(default)]
        value: Option<String>,
    },
    PasteProfileEnv {
        profile: ProfileId,
        text: String,
    },
    RemoveProfile {
        profile: ProfileId,
    },
    GetAccounts {
        device: DeviceId,
    },
    InstallAgent {
        device: DeviceId,
        harness: String,
    },
    CheckAgent {
        harness: String,
    },
    UpdateAgent {
        harness: String,
    },
    AddFoundProfile(create::Found),
    AddKeyProfile(create::WithAKey),
    AddProviderProfile(create::AtAProvider),
    LookAtKey {
        #[serde(default)]
        key: Option<KeyId>,
    },
    TurnKeyAgent(keys::Turn),
    TurnKeyModels {
        key: KeyId,
        models: BTreeSet<String>,
        on: bool,
    },
    SetWord {
        word: String,
        on: bool,
    },
    SetHeardAs {
        word: String,
        heard: String,
        on: bool,
    },
    AddCloudProfile(create::InACloud),
    StartAgentSignIn(ToAnAgent),
    SendAgentSignInCode {
        code: String,
    },
    EndAgentSignIn,
    StartProviderSignIn(crate::sign_ins::ToAProvider),
    EndProviderSignIn,
    FinishProviderSignIn {
        back: String,
    },
    StartChatGptSignIn {
        #[serde(default)]
        profile: Option<ProfileId>,
    },
    FinishChatGptSignIn(BackFromChatGpt),
    SignIn {
        to: String,
    },
    ActOnService {
        owner: ToolOwner,
        act: ServiceAction,
    },
    LookAtService {
        #[serde(default)]
        owner: Option<ToolOwner>,
    },
    StopSignIn,
    PutOff {
        key: String,
    },
    Look(panel::OnScreen),
    LookAway,
    List(Listing),
    ListAway,
    OpenThing(OpensThing),
    CloseThing,
    OpenPage {
        thread: ThreadId,
        url: String,
    },
    OpenFile {
        thread: ThreadId,
        path: String,
    },
    PinPage {
        extension: ExtensionId,
        #[serde(default)]
        page: Option<PageId>,
        pinned: bool,
    },
    Click(Click),
    Picture {
        thread: ThreadId,
        path: String,
    },
    SaveFile {
        thread: ThreadId,
        path: String,
    },
    SaveThing(OpensThing),
    StopSaving {
        saving: u64,
    },
    Watch {
        watching: u64,
        thread: ThreadId,
        screen: ScreenRef,
        takes_video: bool,
    },
    Unwatch {
        watching: u64,
    },
    UseScreen {
        thread: ThreadId,
        screen: ScreenRef,
        inputs: Vec<Input>,
    },
    WhatIs {
        thread: ThreadId,
        screen: ScreenRef,
        x: f32,
        y: f32,
    },
    WriteNote {
        thread: ThreadId,
        text: String,
    },
    SendNote {
        thread: ThreadId,
        text: String,
    },
    OpenSpaceForm {
        #[serde(default)]
        promote: Option<ThreadId>,
    },
    UpdateSpaceForm(SpaceFormUpdate),
    CloseSpaceForm,
    ClosePermissionSheet,
    TogglePermissionSkill {
        id: String,
    },
    ApprovePermissionSheet,
    DeclinePermissionSheet,
    RetryPermissionSheet,
    SubmitConnectorKey {
        #[serde(default)]
        header: String,
        secret: String,
    },
    StartConnectSignIn,
    ReadRequestedSkill {
        permission: meh_proto::id::PermissionId,
        id: String,
        name: String,
        sum: String,
    },
    CreateSpace,
}

pub enum WhileLocked {
    Works,
    Waits,
    IsRefused,
}

impl Ask {
    pub fn works_without_a_gateway(&self) -> bool {
        matches!(
            self,
            Self::Pair { .. }
                | Self::CancelPair
                | Self::Mock { .. }
                | Self::InFront
                | Self::InBack
                | Self::MayNotify { .. }
                | Self::NotifyFinished { .. }
                | Self::RegisterPush { .. }
                | Self::FallsAsleep
                | Self::LookAgain
                | Self::Zone { .. }
                | Self::Covered { .. }
                | Self::ToastsVisible { .. }
                | Self::CloseToast { .. }
                | Self::Chose { .. }
                | Self::Leaving
                | Self::Lock
                | Self::Unlock
                | Self::ChooseLock { .. }
                | Self::Theme { .. }
                | Self::OtherThreads { .. }
                | Self::FoldedSections { .. }
                | Self::SetConversationView { .. }
                | Self::ToggleThreadArtifacts { .. }
                | Self::ToggleThreadArtifactsAll { .. }
                | Self::OpenThreadArtifacts { .. }
                | Self::CloseThreadArtifacts
                | Self::ToastAction { .. }
                | Self::PageSaid { .. }
                | Self::PageCrashed { .. }
                | Self::Draft { .. }
                | Self::Attach { .. }
                | Self::Detach { .. }
                | Self::ClearReply { .. }
                | Self::ClearArtifactOrigin { .. }
                | Self::LookAtService { owner: None }
                | Self::CloseSpaceForm
        )
    }

    pub fn works_while_shut_out(&self) -> bool {
        matches!(
            self,
            Self::Pair { .. }
                | Self::CancelPair
                | Self::Forget
                | Self::Mock { .. }
                | Self::InFront
                | Self::InBack
                | Self::NotifyFinished { .. }
                | Self::FallsAsleep
                | Self::LookAgain
                | Self::Zone { .. }
                | Self::Covered { .. }
                | Self::ToastsVisible { .. }
                | Self::CloseToast { .. }
                | Self::Leaving
                | Self::Lock
                | Self::Unlock
                | Self::ChooseLock { .. }
                | Self::Theme { .. }
                | Self::OtherThreads { .. }
                | Self::FoldedSections { .. }
                | Self::SetConversationView { .. }
                | Self::ToggleThreadArtifacts { .. }
                | Self::ToggleThreadArtifactsAll { .. }
                | Self::OpenThreadArtifacts { .. }
                | Self::CloseThreadArtifacts
                | Self::Draft { .. }
                | Self::WriteNote { .. }
                | Self::Attach { .. }
                | Self::Detach { .. }
                | Self::ClearReply { .. }
                | Self::ClearArtifactOrigin { .. }
                | Self::LookAtService { .. }
                | Self::CloseSpaceForm
        )
    }

    pub fn while_locked(&self) -> WhileLocked {
        match self {
            Self::Lock
            | Self::Unlock
            | Self::CancelPair
            | Self::InFront
            | Self::InBack
            | Self::MayNotify { .. }
            | Self::RegisterPush { .. }
            | Self::FallsAsleep
            | Self::LookAgain
            | Self::Leaving
            | Self::Covered { .. }
            | Self::ToastsVisible { .. }
            | Self::CloseToast { .. }
            | Self::Chose { .. }
            | Self::Theme { .. }
            | Self::OtherThreads { .. }
            | Self::FoldedSections { .. }
            | Self::SetConversationView { .. }
            | Self::ToggleThreadArtifacts { .. }
            | Self::ToggleThreadArtifactsAll { .. }
            | Self::OpenThreadArtifacts { .. }
            | Self::CloseThreadArtifacts
            | Self::Zone { .. }
            | Self::Draft { .. }
            | Self::WriteNote { .. }
            | Self::Attach { .. }
            | Self::Detach { .. }
            | Self::ClearReply { .. }
            | Self::ClearArtifactOrigin { .. }
            | Self::Look(_)
            | Self::LookAway
            | Self::List(_)
            | Self::ListAway
            | Self::CloseThing
            | Self::CloseSpaceForm
            | Self::ClosePermissionSheet
            | Self::StopSaving { .. }
            | Self::Unwatch { .. } => WhileLocked::Works,
            Self::PageSaid {
                of: Some(PageOf::Artifact),
                ..
            } => WhileLocked::IsRefused,
            Self::PageSaid {
                said,
                of: Some(PageOf::Html),
                ..
            } if html_page::runs_an_action(said) => WhileLocked::IsRefused,
            Self::PageSaid { said, .. } if webview_inbound::decides(said) => WhileLocked::IsRefused,
            Self::PageSaid { .. }
            | Self::PageCrashed { .. }
            | Self::Served { .. }
            | Self::Frame { .. }
            | Self::OpenArtifact { .. }
            | Self::CloseArtifact
            | Self::ArtifactVisible { .. }
            | Self::ArtifactResolveConflict { .. }
            | Self::ArtifactReload
            | Self::ArtifactStopEval
            | Self::ArtifactResumeEval
            | Self::ArtifactSnapshot { .. }
            | Self::ArtifactListVersions
            | Self::ArtifactPreviewVersion { .. }
            | Self::ArtifactReadSource
            | Self::ArtifactExportHtml { .. }
            | Self::ArtifactCompose { .. }
            | Self::SendArtifactMessage { .. }
            | Self::Open { .. }
            | Self::OpenLink { .. }
            | Self::OpenPage { .. }
            | Self::OpenFile { .. }
            | Self::OpenThing(_)
            | Self::Close
            | Self::Picture { .. }
            | Self::SaveFile { .. }
            | Self::SaveThing(_)
            | Self::Compose { .. }
            | Self::Continue { .. }
            | Self::FindChoices { .. }
            | Self::Jump { .. }
            | Self::Refresh
            | Self::Skills { .. }
            | Self::ReviewSkill { .. }
            | Self::Usage { .. }
            | Self::DeviceLoad { .. }
            | Self::LookAtKey { .. }
            | Self::LookAtService { .. }
            | Self::History { .. }
            | Self::OlderHistory
            | Self::TurnSecurity { .. }
            | Self::GetAccounts { .. }
            | Self::StartAgentSignIn(_)
            | Self::EndAgentSignIn
            | Self::StartProviderSignIn(_)
            | Self::EndProviderSignIn
            | Self::FinishProviderSignIn { .. }
            | Self::StartChatGptSignIn { .. }
            | Self::FinishChatGptSignIn(_)
            | Self::SignIn { .. }
            | Self::StopSignIn
            | Self::Toast { .. } => WhileLocked::Waits,
            Self::Pair { .. }
            | Self::Mock { .. }
            | Self::Forget
            | Self::ChooseLock { .. }
            | Self::Say { .. }
            | Self::Start { .. }
            | Self::Answer { .. }
            | Self::Tell { .. }
            | Self::Pick { .. }
            | Self::SeeNotifications
            | Self::ReadNotifications { .. }
            | Self::PutOff { .. }
            | Self::Click(_)
            | Self::OpenPrompt { .. }
            | Self::PinPage { .. }
            | Self::MoveInSidebar { .. }
            | Self::DropInSidebar { .. }
            | Self::DropOnSpace { .. }
            | Self::ChangeArtifact { .. }
            | Self::ArtifactRestoreVersion { .. }
            | Self::AnswerHtmlConfirmation { .. }
            | Self::AnswerArtifactConfirmation { .. }
            | Self::ClearNotifications { .. }
            | Self::DismissAutomationFindings { .. }
            | Self::CopyMessage
            | Self::ReplyToMessage { .. }
            | Self::JumpTo { .. }
            | Self::JumpToReply { .. }
            | Self::FindWords { .. }
            | Self::FindStep { .. }
            | Self::Dismiss
            | Self::Watch { .. }
            | Self::UseScreen { .. }
            | Self::WhatIs { .. }
            | Self::SendNote { .. }
            | Self::TurnSkillOn { .. }
            | Self::LeaveSkillOff { .. }
            | Self::SetSkill { .. }
            | Self::ActOnService { .. }
            | Self::NotifyFinished { .. }
            | Self::RenameProfile { .. }
            | Self::SuggestTitle { .. }
            | Self::GroupProfile { .. }
            | Self::SetProfileEnv { .. }
            | Self::PasteProfileEnv { .. }
            | Self::RemoveProfile { .. }
            | Self::InstallAgent { .. }
            | Self::CheckAgent { .. }
            | Self::UpdateAgent { .. }
            | Self::AddFoundProfile(_)
            | Self::AddKeyProfile(_)
            | Self::AddCloudProfile(_)
            | Self::AddProviderProfile(_)
            | Self::TurnKeyAgent(_)
            | Self::TurnKeyModels { .. }
            | Self::SetWord { .. }
            | Self::SetHeardAs { .. }
            | Self::SendAgentSignInCode { .. }
            | Self::OpenSpaceForm { .. }
            | Self::UpdateSpaceForm(_)
            | Self::TogglePermissionSkill { .. }
            | Self::ApprovePermissionSheet
            | Self::DeclinePermissionSheet
            | Self::RetryPermissionSheet
            | Self::SubmitConnectorKey { .. }
            | Self::StartConnectSignIn
            | Self::ReadRequestedSkill { .. }
            | Self::CreateSpace
            | Self::TurnScope { .. }
            | Self::SettleQuestion { .. }
            | Self::SuspendDevice { .. }
            | Self::ResumeDevice { .. }
            | Self::RemoveDevice { .. }
            | Self::RenameDevice { .. }
            | Self::ToastAction { .. } => WhileLocked::IsRefused,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Does {
    Stop,
    Pin { pinned: bool },
    Rename { title: String },
    Read,
    Unread,
    Archive,
    Restore,
    Detach,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum ArtifactDoes {
    Pin {
        pinned: bool,
    },
    Rename {
        #[serde(default)]
        name: Option<String>,
        #[serde(default, deserialize_with = "meh_proto::compat_serde::double_option")]
        icon: Option<Option<String>>,
    },
    Move {
        thread: ThreadId,
    },
    Archive,
    Restore,
    Delete,
}

impl ArtifactDoes {
    pub fn scope(&self) -> Scope {
        match self {
            Self::Delete => Scope::Admin,
            Self::Pin { .. }
            | Self::Rename { .. }
            | Self::Move { .. }
            | Self::Archive
            | Self::Restore => Scope::Operate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn sources(folder: &Path, kind: &str) -> Vec<(String, String)> {
        let entries = std::fs::read_dir(folder).expect("a folder").flatten();
        let read = |path: std::path::PathBuf| match path.is_dir() {
            true => sources(&path, kind),
            false if path.extension().is_some_and(|its| its == kind) => {
                let source = std::fs::read_to_string(&path).expect("a source");
                vec![(path.display().to_string(), source)]
            }
            false => vec![],
        };
        entries.flat_map(|entry| read(entry.path())).collect()
    }

    const ASKS: &[&str] = &["\"ask\":", "\"ask\" to", "ask("];
    const COMMANDS: &[&str] = &["\"do\":", "\"do\" to", "act(thread,"];

    fn names_after(starts: &[&str], source: &str) -> BTreeSet<String> {
        let after = starts.iter().flat_map(|start| source.split(start).skip(1));
        let name = |after: &str| {
            let (name, _) = after.trim_start().strip_prefix('"')?.split_once('"')?;
            Some(name.to_owned())
        };
        after.filter_map(name).collect()
    }

    fn knows<T: serde::de::DeserializeOwned>(said: &serde_json::Value) -> bool {
        let error = serde_json::from_value::<T>(said.clone()).err();
        error.is_none_or(|error| !error.to_string().contains("unknown variant"))
    }

    #[test]
    fn both_apps_only_ask_what_there_is() {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
        for (folder, kind) in [("ios/Meh", "swift"), ("android/app/src/main", "kt")] {
            let sources = sources(&root.join(folder), kind);
            let asks = sources.iter().flat_map(|(_, its)| names_after(ASKS, its));
            let asked: BTreeSet<_> = asks.collect();
            assert!(asked.len() > 40, "{folder} asks {asked:?}");
            for name in asked {
                let is_known = knows::<Ask>(&json!({"ask": name}));
                assert!(is_known, "{folder} asks for {name}, which nothing answers");
            }
            let mut checked = BTreeSet::new();
            for (path, source) in &sources {
                let takes = match path {
                    _ if path.contains("/Live/") => knows::<Input>,
                    _ if path.contains("/Artifact") => knows::<ArtifactDoes>,
                    _ => knows::<Does>,
                };
                for name in names_after(COMMANDS, source) {
                    assert!(
                        takes(&json!({"do": name})),
                        "{path} sends {name}, which nothing does"
                    );
                    checked.insert(name);
                }
            }
            assert!(checked.len() > 8, "{folder} sends {checked:?}");
        }
    }

    #[test]
    fn what_an_ask_names_by_id_isnt_taken_for_the_requests_number() {
        let asked = |ask: serde_json::Value| serde_json::from_value::<Asked>(ask).unwrap();
        let toast = asked(json!({"ask": "toast_action", "id": 7}));
        assert!(matches!(
            toast,
            Asked {
                id: None,
                ask: Ask::ToastAction { id: 7 }
            }
        ));
        let skill = asked(json!({"ask": "toggle_permission_skill", "id": "docs"}));
        assert!(matches!(skill.ask, Ask::TogglePermissionSkill { id } if id == "docs"));
        let reads = asked(json!({
            "request_id": 3, "ask": "read_requested_skill", "id": "docs",
            "permission": meh_proto::id::PermissionId::made_at(1), "name": "Docs", "sum": "a",
        }));
        assert_eq!(reads.id, Some(3));
        assert!(matches!(reads.ask, Ask::ReadRequestedSkill { id, .. } if id == "docs"));
    }
}
