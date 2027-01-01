use super::super::{AgentGateway, answers};
use crate::{
    components::{
        github::{self, tests::Desk},
        spaces::tests::{keep_space, owned_by},
    },
    now_ms,
    test_harness::{Adds, hello},
};
use meh_daemon_common::mcp::skills::tests::Files;
use meh_link::{
    api::{
        Finished, GatewayEnvelope, GatewayRequest, Report, StartThread, SuggestionAct,
        ThreadCommand, ThreadRequest, WorkerInfo, WorkerRequest,
        artifacts::{
            CreateArtifactRequest, EditArtifactRequest, ManageArtifactAction,
            WorkerEvalArtifactRequest, WorkerListArtifactsRequest, WorkerManageArtifactRequest,
            WorkerMutateArtifactStateRequest, WorkerReadArtifactRequest,
        },
        gateway_rpc,
        mismatches::{Mismatch, NumberedMismatch, Was},
        spaces::{SpaceFiles, SpaceIconChange, SpaceMemory, SpaceMemorySnapshot},
        thread_rpc,
        threads::{SearchThreads, UsePanel},
        usage::{Ended, TurnUsed},
        worker_commands::WorkerCommand,
        worker_rpc,
    },
    icons::IconOverride,
    pairing::Bytes,
    shared::{AskedFor, Export, ExportTo, McpServer, SkillOrigin, State, Where},
    system_load::SystemLoad,
};
use meh_proto::{
    artifact::{ArtifactKind, INDEX_HTML, StateMutation, StateOp},
    content::Block,
    event::{ModelChoice, Sender},
    extension::{CODE, MANIFEST, Package},
    folder::{Found, Look, Seen},
    id::{
        ArtifactId, ConnectorId, DeviceId, EditId, MessageId, ProfileId, ProjectId, QuestionId,
        SecretRequestId, SpaceId, SuggestionId, ThreadId, WaitId,
    },
    pr::{NewPr, PULL_REQUEST_PANEL, PrChange, PrId},
    profile::{Account, Harness},
};
use meh_testing::soon;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::LazyLock};

const TOY: &str = "own:toy";
const SKILL: &str = "skill://notes/weekly/SKILL.md";
const REFUNDS: &str = "skill://refunds/SKILL.md";

fn parent() -> ThreadId {
    static ID: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(1));
    *ID
}

fn child() -> ThreadId {
    static ID: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(2));
    *ID
}

fn alone() -> ThreadId {
    static ID: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(3));
    *ID
}

fn space() -> SpaceId {
    static ID: LazyLock<SpaceId> = LazyLock::new(|| SpaceId::made_at(1));
    *ID
}

fn profile() -> ProfileId {
    static ID: LazyLock<ProfileId> = LazyLock::new(|| ProfileId::made_at(1));
    *ID
}

fn from_the_parent() -> Sender {
    Sender {
        thread: parent(),
        title: "Parent".into(),
    }
}

fn comment() -> PrChange {
    PrChange::Comment {
        text: "Looks good".into(),
    }
}

fn pull_request() -> PrId {
    PrId::new("acme/api", 7).unwrap()
}

fn next_command(last: Option<&ThreadCommand>) -> Option<ThreadCommand> {
    use ThreadCommand as To;
    let from = from_the_parent;
    let message = MessageId::made_at(1);
    let question = QuestionId::made_at(1);
    Some(match last {
        None => To::Send {
            id: Some(message),
            content: vec![Block::text("Look again")],
            from: Some(from()),
            artifact: None,
            seen: None,
            saw: Default::default(),
            reply_to: None,
        },
        Some(To::Send { .. }) => To::Edit {
            message,
            content: vec![],
            edit: None,
        },
        Some(To::Edit { .. }) => To::Remove { message },
        Some(To::Remove { .. }) => To::BeginEdit {
            message,
            edit: EditId::made_at(1),
        },
        Some(To::BeginEdit { .. }) => To::LeaveEdit {
            message,
            edit: EditId::made_at(1),
        },
        Some(To::LeaveEdit { .. }) => To::SendPaused { message },
        Some(To::SendPaused { .. }) => To::Move {
            message,
            before: None,
        },
        Some(To::Move { .. }) => To::CancelWait {
            wait: WaitId::made_at(1),
        },
        Some(To::CancelWait { .. }) => To::EditGoal {
            goal: message,
            text: "Ship it".into(),
        },
        Some(To::EditGoal { .. }) => To::ResumeGoal { goal: message },
        Some(To::ResumeGoal { .. }) => To::ClearGoal { goal: message },
        Some(To::ClearGoal { .. }) => To::StopTask { task: "1".into() },
        Some(To::StopTask { .. }) => To::Stop,
        Some(To::Stop) => To::InterruptTurn {
            messages: vec![],
            keeps_what_runs: false,
        },
        Some(To::InterruptTurn { .. }) => To::Answer {
            question,
            answer: "Left".into(),
        },
        Some(To::Answer { .. }) => To::DismissQuestion { question },
        Some(To::DismissQuestion { .. }) => To::GiveSecret {
            request: SecretRequestId::made_at(1),
            value: None,
        },
        Some(To::GiveSecret { .. }) => To::AnswerAsThread {
            question,
            answer: "Left".into(),
            from: from(),
        },
        Some(To::AnswerAsThread { .. }) => To::Suggestion {
            suggestion: SuggestionId::made_at(1),
            act: SuggestionAct::Start,
        },
        Some(To::Suggestion { .. }) => To::Choose {
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
        },
        Some(To::Choose { .. }) => To::Rename {
            title: "Child".into(),
        },
        Some(To::Rename { .. }) => To::RenameAsThread {
            title: "Child".into(),
            from: from(),
        },
        Some(To::RenameAsThread { .. }) => To::SetParent { parent: None },
        Some(To::SetParent { parent: None }) => To::SetParent {
            parent: Some(from()),
        },
        Some(To::SetParent { parent: Some(_) }) => To::DontResume { until_ms: None },
        Some(To::DontResume { .. }) => To::Pin { pinned: true },
        Some(To::Pin { .. }) => To::Read { upto: 1 },
        Some(To::Read { .. }) => To::Unread,
        Some(To::Unread) => To::Archive,
        Some(To::Archive) => To::Expire { archived_at_ms: 1 },
        Some(To::Expire { .. }) => To::Restore,
        Some(To::Restore) => To::Keep,
        Some(To::Keep) => To::LetRun { mark: "1".into() },
        Some(To::LetRun { .. }) => To::StopTrying,
        Some(To::StopTrying) => To::Note {
            by: TOY.into(),
            note: Value::Null,
        },
        Some(To::Note { .. }) => To::Delete,
        Some(To::Delete) => To::ArchiveAsThread { from: from() },
        Some(To::ArchiveAsThread { .. }) => return None,
    })
}

fn is_for_agents(command: &ThreadCommand) -> bool {
    matches!(
        command,
        ThreadCommand::Send { .. }
            | ThreadCommand::AnswerAsThread { .. }
            | ThreadCommand::RenameAsThread { .. }
            | ThreadCommand::Stop
            | ThreadCommand::ArchiveAsThread { .. }
            | ThreadCommand::SetParent { parent: Some(_) }
    )
}

fn commands() -> impl Iterator<Item = (ThreadId, ThreadCommand)> {
    let all = std::iter::successors(next_command(None), |last| next_command(Some(last)));
    all.map(|command| match command {
        ThreadCommand::SetParent { .. } => (alone(), command),
        command => (child(), command),
    })
}

fn starts(project: ProjectId, on: DeviceId) -> StartThread {
    StartThread {
        id: ThreadId::made_at(4),
        on: Where::Computer { id: on },
        target: project.into(),
        profile: profile(),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        content: vec![Block::text("Fix the race")],
        parent: Some(parent()),
        sender: Some(from_the_parent()),
        artifact: None,
        title: None,
        notes: Default::default(),
        message: Some(MessageId::made_at(2)),
        may_wait: false,
        habitat: None,
        prompt_source: None,
    }
}

fn turn(project: ProjectId) -> TurnUsed {
    TurnUsed {
        number: 1,
        thread: child(),
        parent: Some(parent()),
        seq: 1,
        target: project.into(),
        profile: profile(),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        began_ms: now_ms(),
        ended_ms: now_ms(),
        end: Ended::Finished,
        usage: Default::default(),
        by_itself: false,
        rests: vec![],
        pull_request: None,
        did: None,
        made: None,
    }
}

fn next(
    last: Option<&WorkerRequest>,
    project: ProjectId,
    by: DeviceId,
    artifact: ArtifactId,
    automation: meh_proto::id::AutomationId,
    automation_run: meh_proto::id::AutomationRunId,
    automation_thread: ThreadId,
) -> Vec<WorkerRequest> {
    let one = match last {
        None => worker_rpc::Computers {
            target: project.into(),
        }
        .into(),
        Some(WorkerRequest::Computers(_)) => {
            let only = None;
            worker_rpc::Profiles {
                target: project.into(),
                only,
            }
            .into()
        }
        Some(WorkerRequest::Profiles(_)) => worker_rpc::Projects {
            target: project.into(),
        }
        .into(),
        Some(WorkerRequest::Projects(_)) => worker_rpc::Threads {
            target: project.into(),
            only: None,
            in_its_group: true,
            with_families: true,
        }
        .into(),
        Some(WorkerRequest::Threads(_)) => worker_rpc::Start {
            start: Box::new(starts(project, by)),
            from: None,
            parcel: None,
        }
        .into(),
        Some(WorkerRequest::Start(_)) => {
            let told = commands().map(|(thread, command)| worker_rpc::Thread {
                thread,
                command,
                parcel: None,
            });
            return told.map(WorkerRequest::from).collect();
        }
        Some(WorkerRequest::Thread(_)) => worker_rpc::Search {
            search: SearchThreads {
                chat: None,
                knows_chats: true,
                words: "race".into(),
                project: Some(project),
                space: None,
                kind: None,
                file: None,
                knows_spaces: true,
            },
            in_group_of: None,
        }
        .into(),
        Some(WorkerRequest::Search(_)) => worker_rpc::OpenPr {
            new: Box::new(NewPr {
                repository: "acme/api".into(),
                from: "acme/api".into(),
                branch: "meh/fix-it".into(),
                title: "Fix it".into(),
                body: String::new(),
                draft: false,
            }),
        }
        .into(),
        Some(WorkerRequest::OpenPr(_)) => worker_rpc::Pushed {
            thread: parent(),
            repository: "acme/api".into(),
            branch: "meh/fix-it".into(),
        }
        .into(),
        Some(WorkerRequest::Pushed(_)) => worker_rpc::Pr {
            pr: pull_request(),
            at_most_ms: 0,
        }
        .into(),
        Some(WorkerRequest::Pr(_)) => worker_rpc::ChangePr {
            pr: pull_request(),
            change: comment(),
        }
        .into(),
        Some(WorkerRequest::ChangePr(_)) => {
            let wanted = [format!("notes:{SKILL}"), format!("shop:{REFUNDS}")];
            let wanted = wanted.map(|skill| worker_rpc::WantSkill {
                thread: parent(),
                skill,
                was_found: true,
            });
            return wanted.map(WorkerRequest::from).into();
        }
        Some(WorkerRequest::WantSkill(_)) => worker_rpc::GitHubToken {}.into(),
        Some(WorkerRequest::GitHubToken(_)) => worker_rpc::TurnsUsed {
            ledger: "ledger".into(),
            turns: vec![turn(project)],
        }
        .into(),
        Some(WorkerRequest::TurnsUsed(_)) => {
            let from = SkillOrigin::Repository("acme/skills".into());
            let what = Mismatch::of_files(from, "weekly", [("SKILL.md".to_owned(), Was::Changed)]);
            let found = vec![NumberedMismatch { number: 1, what }];
            worker_rpc::Mismatches { found }.into()
        }
        Some(WorkerRequest::Mismatches(_)) => worker_rpc::Measured {
            load: SystemLoad::default(),
            moments: vec![],
            memory: BTreeMap::new(),
            cpu: None,
            taken: None,
            own: None,
            cleaned: None,
        }
        .into(),
        Some(WorkerRequest::Measured(_)) => worker_rpc::TryExtension {
            thread: parent(),
            folder: "panels/toy".into(),
        }
        .into(),
        Some(WorkerRequest::TryExtension(_)) => worker_rpc::ReadPanel {
            thread: parent(),
            panel: TOY.into(),
        }
        .into(),
        Some(WorkerRequest::ReadPanel(_)) => worker_rpc::Permission {
            thread: parent(),
            call: "1".into(),
            change: "rename_device".into(),
            with: json!({"device": "atlas", "name": "Den"}),
        }
        .into(),
        Some(WorkerRequest::Permission(_)) => worker_rpc::ReadSettings {
            thread: parent(),
            about: "extensions".into(),
        }
        .into(),
        Some(WorkerRequest::ReadSettings(_)) => gateway_rpc::Describe {
            thread: child(),
            limit: 1000,
            at: None,
            text_offset: None,
        }
        .into(),
        Some(WorkerRequest::Describe(_)) => gateway_rpc::Commits { thread: child() }.into(),
        Some(WorkerRequest::Commits(_)) => gateway_rpc::Finished {
            finished: Finished {
                from_chat: None,
                thread: child(),
                parent: parent(),
                title: "Child".into(),
                summary: "Done".into(),
                end: Default::default(),
                waits_for_you: false,
                line: Some(5),
                question: None,
                from_project: None,
                from_space: None,
                shown: None,
            },
        }
        .into(),
        Some(WorkerRequest::Finished(_)) => worker_rpc::SpaceMemory {
            space: space(),
            snapshot: SpaceMemorySnapshot {
                text: "Ship on Fridays".into(),
                content_hash: "abc".into(),
                oversized: false,
                observed_at_ms: now_ms(),
            },
        }
        .into(),
        Some(WorkerRequest::SpaceMemory(_)) => worker_rpc::ReadSpaceContext {
            space: space(),
            thread: owned_by(by).thread_id,
            memory_offset: None,
            memory_limit: None,
        }
        .into(),
        Some(WorkerRequest::ReadSpaceContext(_)) => worker_rpc::ReadSpaceFile {
            space: space(),
            thread: owned_by(by).thread_id,
            path: "notes.md".into(),
            offset: None,
            limit: None,
        }
        .into(),
        Some(WorkerRequest::ReadSpaceFile(_)) => worker_rpc::UpdateSpace {
            space: space(),
            thread: owned_by(by).thread_id,
            name: None,
            brief: Some("Ship on Fridays".into()),
            link_projects: [project].into(),
            unlink_projects: Default::default(),
            icon: Some(SpaceIconChange::Set {
                icon: IconOverride {
                    glyph: Some("rocket".into()),
                    ..IconOverride::default()
                },
            }),
        }
        .into(),
        Some(WorkerRequest::UpdateSpace(_)) => worker_rpc::CreateArtifact {
            request: Box::new(CreateArtifactRequest {
                thread: parent(),
                kind: ArtifactKind::Widget,
                name: "Widget".into(),
                icon: None,
                files: BTreeMap::from([(
                    INDEX_HTML.to_owned(),
                    Bytes(b"<h1>Widget</h1>".to_vec()),
                )]),
                initial_state: Some(json!({"count": 0})),
                idempotency_key: Some("every-request-create".into()),
            }),
        }
        .into(),
        Some(WorkerRequest::CreateArtifact(_)) => worker_rpc::EditArtifact {
            request: Box::new(EditArtifactRequest {
                thread: parent(),
                artifact,
                expected_version: 1,
                expected_state_rev: None,
                file: None,
                edits: vec![],
                put_files: BTreeMap::from([(
                    INDEX_HTML.to_owned(),
                    Bytes(b"<h1>Updated</h1>".to_vec()),
                )]),
                replace_files: false,
                from_folder: false,
                delete_files: vec![],
                state_ops: vec![],
                next_state_schema_version: None,
                save_checkpoint: false,
                note: Some("Update".into()),
            }),
        }
        .into(),
        Some(WorkerRequest::EditArtifact(_)) => worker_rpc::ReadArtifact {
            request: WorkerReadArtifactRequest {
                thread: parent(),
                artifact,
                version: None,
                include_files: vec![INDEX_HTML.to_owned()],
                include_state: true,
                include_diagnostics: true,
            },
        }
        .into(),
        Some(WorkerRequest::ReadArtifact(_)) => worker_rpc::MutateArtifactState {
            request: Box::new(WorkerMutateArtifactStateRequest {
                thread: parent(),
                artifact,
                mutation: StateMutation {
                    operation_id: "op-1".into(),
                    base_state_rev: 0,
                    base_content_version: Some(2),
                    state_schema_version: 1,
                    ops: vec![StateOp::Set {
                        path: vec!["count".into()],
                        value: json!(1),
                    }],
                },
            }),
        }
        .into(),
        Some(WorkerRequest::MutateArtifactState(_)) => worker_rpc::ListArtifacts {
            request: WorkerListArtifactsRequest {
                thread: parent(),
                include_archived: false,
                query: None,
                limit: None,
            },
        }
        .into(),
        Some(WorkerRequest::ListArtifacts(_)) => worker_rpc::ManageArtifact {
            request: WorkerManageArtifactRequest {
                thread: parent(),
                artifact,
                action: ManageArtifactAction::Rename {
                    name: "Renamed".into(),
                    icon: None,
                    was: None,
                },
            },
        }
        .into(),
        Some(WorkerRequest::ManageArtifact(_)) => worker_rpc::ListAutomations {
            thread: parent(),
            owner: meh_proto::thread::ThreadTarget::Project(project),
        }
        .into(),
        Some(WorkerRequest::ListAutomations(_)) => worker_rpc::ProposeCreateAutomation {
            thread: parent(),
            call: "auto-create".into(),
            request: Box::new(meh_link::api::automations::CreateAutomationInput {
                owner: meh_proto::thread::ThreadTarget::Project(project),
                name: "Check".into(),
                prompt: "Check CI".into(),
                schedule: meh_link::api::automations::AutomationSchedule::Interval {
                    every_ms: 3_600_000,
                },
                active_hours: None,
                min_interval_ms: None,
                timezone: Some("UTC".into()),
                profile: None,
                model: None,
                effort: None,
                on: Where::Anywhere,
                target_project: None,
                allow_pay_per_use: false,
                report_mode: meh_link::api::automations::ReportMode::QuietUnlessFindings,
                enabled: true,
            }),
        }
        .into(),
        Some(WorkerRequest::ProposeCreateAutomation(_)) => worker_rpc::ProposeUpdateAutomation {
            thread: parent(),
            call: "auto-update".into(),
            automation,
            patch: Box::new(meh_link::api::automations::UpdateAutomationPatch {
                enabled: Some(false),
                ..Default::default()
            }),
        }
        .into(),
        Some(WorkerRequest::ProposeUpdateAutomation(_)) => worker_rpc::ReportAutomationRun {
            thread: automation_thread,
            automation,
            run: automation_run,
            report: Box::new(meh_link::api::automations::AutomationReportInput {
                outcome: meh_link::api::automations::AutomationReportOutcome::Quiet,
                summary: None,
                state_json: None,
                next_run_in_ms: None,
                pause: false,
                complete: false,
            }),
        }
        .into(),
        Some(WorkerRequest::ReportAutomationRun(_)) => worker_rpc::EvalArtifact {
            request: Box::new(WorkerEvalArtifactRequest {
                thread: parent(),
                artifact,
                script: "return document.title;".into(),
                screenshot: false,
                frame_id: None,
                timeout_ms: Some(1_000),
            }),
        }
        .into(),
        Some(WorkerRequest::EvalArtifact(_)) => worker_rpc::ListEvents { thread: parent() }.into(),
        Some(WorkerRequest::ListEvents(_)) => worker_rpc::SubscribeToEvent {
            thread: parent(),
            wait: meh_proto::id::WaitId::made_at(1),
            until_ms: now_ms() + 60_000,
            connector: "Tracker".into(),
            event: "ticket.created".into(),
            arguments: json!({}),
        }
        .into(),
        Some(WorkerRequest::SubscribeToEvent(_)) => return vec![],
    };
    vec![one]
}

fn every_request(
    project: ProjectId,
    by: DeviceId,
    artifact: ArtifactId,
    automation: meh_proto::id::AutomationId,
    automation_run: meh_proto::id::AutomationRunId,
    automation_thread: ThreadId,
) -> Vec<WorkerRequest> {
    let mut all: Vec<WorkerRequest> = vec![];
    loop {
        let more = next(
            all.last(),
            project,
            by,
            artifact,
            automation,
            automation_run,
            automation_thread,
        );
        if more.is_empty() {
            return all;
        }
        all.extend(more);
    }
}

fn toy() -> Package {
    let manifest = json!({
        "name": "toy", "description": "",
        "extensions": {"tools.meh": {"api": 11, "panel": {"name": "Toy", "icon": "box"}}},
    });
    let code = "import { extension, ui } from \"meh\";
        export default extension({ panel: { render: () => ui.text(\"One\") } });";
    Package::new(manifest.to_string(), code)
}

fn in_folder(look: &Look) -> Seen {
    let Package { manifest, code, .. } = toy();
    let found = match look {
        Look::Read { path } if path.ends_with(MANIFEST) => Found::Answer(json!({"text": manifest})),
        Look::Read { path } if path.ends_with(CODE) => Found::Answer(json!({"text": code})),
        _ => Found::Failed("no such file".to_owned()),
    };
    let stamp = json!(found).to_string();
    Seen { stamp, found }
}

fn reply(what: GatewayRequest) -> Value {
    match what {
        GatewayRequest::Start(gateway_rpc::Start { start, .. })
        | GatewayRequest::StartInSandbox(gateway_rpc::StartInSandbox {
            start: gateway_rpc::Start { start, .. },
        }) => json!(start.id),
        GatewayRequest::Search(_) => json!([]),
        GatewayRequest::Describe(_) => json!("Fix the race"),
        GatewayRequest::Commits(_) => {
            json!({"branch": "meh/fix-it", "commit": "abc", "bundle": ""})
        }
        GatewayRequest::Thread(gateway_rpc::Thread {
            command: ThreadRequest::LookInFolder(thread_rpc::LookInFolder { look }),
            ..
        }) => json!(in_folder(&look)),
        GatewayRequest::Worker(gateway_rpc::Worker {
            command: WorkerCommand::ReadSpaceMemory(_),
        }) => json!(SpaceMemory {
            text: "Ship on Fridays".into(),
            content_hash: "abc".into(),
            is_live: true,
            ..SpaceMemory::default()
        }),
        GatewayRequest::Worker(gateway_rpc::Worker {
            command: WorkerCommand::ReadSpaceFiles(asked),
        }) => {
            if asked.path.is_empty() {
                json!(SpaceFiles::Folder { entries: vec![] })
            } else {
                json!(SpaceFiles::File {
                    mime: "text/markdown".into(),
                    bytes: Bytes(b"Launch notes".to_vec()),
                    content_hash: "def".into(),
                })
            }
        }
        _ => Value::Null,
    }
}

async fn changes_no_setting_or_key(is_the_gateway: bool) {
    let mut desk = Desk::for_a_project_at("acme/api").await;
    let gateway = desk.bench.gateway.clone();
    if is_the_gateway {
        desk.worker.id = gateway.id();
        desk.worker.comes_back(&gateway);
    }
    let (by, link) = (desk.worker.id, desk.worker.link);
    let project = *gateway.index().state.projects.keys().next().unwrap();
    let account = Account::Subscription {
        email: None,
        plan: None,
        organization: None,
    };
    let codex = Adds::Profile {
        id: profile(),
        harness: Harness::Codex,
        account,
    };
    gateway.set(codex).unwrap();
    gateway.keeps(TOY, toy());
    let [notes_id, shop_id] = [1, 2].map(ConnectorId::made_at);
    let notes = Adds::Connector {
        id: notes_id,
        name: "Notes".into(),
        server: McpServer::Command {
            command: "notes".into(),
            args: vec![],
            secrets: vec![],
        },
    };
    gateway.set(notes).unwrap();
    let shop = Adds::Connector {
        id: shop_id,
        name: "Shop".into(),
        server: McpServer::Http {
            url: Files::with_refunds().serve().await,
            secrets: BTreeMap::new(),
            sign_in: false,
        },
    };
    gateway.set(shop).unwrap();
    let events = meh_testing::EventServer::start().await;
    let tracker = Adds::Connector {
        id: ConnectorId::made_at(3),
        name: "Tracker".into(),
        server: McpServer::Http {
            url: format!("http://0.0.0.0:{}/mcp", events.port),
            secrets: BTreeMap::new(),
            sign_in: false,
        },
    };
    gateway.set(tracker).unwrap();
    let shop = SkillOrigin::Connector(shop_id.into());
    let mut wanted = [
        (SkillOrigin::Connector(notes_id.into()), SKILL),
        (shop.clone(), REFUNDS),
    ]
    .into_iter();
    let export = Export {
        to: ExportTo::OpenTelemetry {
            address: "https://traces.example.com".into(),
            header: None,
        },
        since_ms: 0,
    };
    let exports = |state: &mut State| state.export = Some(export);
    desk.bench.edits(exports).unwrap();
    keep_space(&gateway, space(), &owned_by(by));
    let mut info = WorkerInfo {
        online: true,
        ..WorkerInfo::default()
    };
    info.agents.profiles.insert(profile());
    info.agents.installed = vec![Harness::Codex.name().into()];
    info.projects.has.insert(project);
    info.threads.hears_once = true;
    info.threads.tells_of_each = true;
    info.threads.sets_parents = true;
    info.spaces.is_supported = true;
    info.spaces.folders.insert(space());
    info.artifacts.is_supported = true;
    let has = |parent, pr| {
        let mut its = github::tests::with(pr, None);
        its.parent = parent;
        (project, its)
    };
    let automation_thread = ThreadId::made_at(99);
    let mut running_auto = has(None, 10);
    let _ = running_auto.1.apply(&meh_proto::event::Event {
        seq: running_auto.1.seq + 1,
        at_ms: 100,
        kind: meh_proto::event::EventKind::TurnStarted,
    });
    let threads = [
        (parent(), has(None, 7)),
        (child(), has(Some(parent()), 8)),
        (alone(), has(None, 9)),
        (automation_thread, running_auto),
    ];
    desk.worker.reports(&gateway, hello(info, threads));
    gateway
        .set(meh_link::api::settings::Change::Advanced {
            limit: meh_link::shared::limits::LimitChange::Automations(true),
            from: None,
        })
        .unwrap();
    let seeded_automation = meh_proto::id::AutomationId::made_at(10);
    let seeded_run = meh_proto::id::AutomationRunId::made_at(11);
    gateway
        .with(|core| {
            core.save(crate::While::ItsTheGateway, crate::Keep::ForSure, |step| {
                let def = meh_link::api::automations::AutomationDefinition {
                    name: "Seeded".into(),
                    prompt: "Check".into(),
                    schedule: meh_link::api::automations::AutomationSchedule::Interval {
                        every_ms: 3_600_000,
                    },
                    active_hours: None,
                    envelope: meh_link::api::automations::ApprovedEnvelope {
                        min_interval_ms: 3_600_000,
                        active_hours: None,
                        timezone: "UTC".into(),
                        profile: None,
                        model: None,
                        effort: None,
                        on: Where::Anywhere,
                        target_project: None,
                        allow_pay_per_use: false,
                        report_mode: meh_link::api::automations::ReportMode::QuietUnlessFindings,
                    },
                    created_by: meh_link::api::automations::CreatedBy::User,
                    enabled: true,
                    paused_reason: None,
                    paused_error: None,
                };
                let detail = meh_link::api::automations::AutomationDetail {
                    id: seeded_automation,
                    owner: meh_proto::thread::ThreadTarget::Project(project),
                    definition_rev: 1,
                    next_run_ms: None,
                    active_run: Some(seeded_run),
                    definition: def,
                    progress: meh_link::api::automations::AutomationProgress::default(),
                };
                crate::components::automations::insert_automation(step, &detail)?;
                let run = meh_link::api::automations::AutomationRun {
                    id: seeded_run,
                    automation_id: seeded_automation,
                    thread_id: Some(automation_thread),
                    worker_device_id: Some(by),
                    scheduled_for_ms: 1,
                    started_at_ms: Some(1),
                    finished_at_ms: None,
                    lifecycle: meh_link::api::automations::RunLifecycle::Running,
                    status: meh_link::api::automations::RunStatus::Running,
                    summary: None,
                    error: None,
                    reviewed_at_ms: None,
                    promoted_at_ms: None,
                };
                crate::components::automations::reserve_run(step, &run, &detail)?;
                crate::components::threads::set_automation(
                    step,
                    automation_thread,
                    meh_link::api::ListedAutomation {
                        id: seeded_automation,
                        run: seeded_run,
                        owner: meh_proto::thread::ThreadTarget::Project(project),
                        promoted: false,
                    },
                )?;
                Ok(())
            })
        })
        .unwrap();
    let mut art_worker = crate::test_harness::artifact_worker::ArtifactWorkerHandle::spawn(
        gateway.clone(),
        desk.worker,
    );
    let its = gateway.clone();
    let mut other_orders = std::mem::replace(
        &mut art_worker.other_orders,
        tokio::sync::mpsc::channel(1).1,
    );
    tokio::spawn(async move {
        while let Some(GatewayEnvelope {
            id: order, what, ..
        }) = other_orders.recv().await
        {
            let result = Ok(reply(what));
            let _ = its.report(by, link, vec![Report::Answer { order, result }]);
        }
    });
    let click = UsePanel {
        thread: parent(),
        panel: PULL_REQUEST_PANEL.into(),
        action: json!(comment()),
    };
    gateway.with(|core| github::note_click(&mut core.view(), by, &click));

    let seeded_artifact = crate::workflows::artifacts::create(
        &gateway,
        by,
        &CreateArtifactRequest {
            thread: parent(),
            kind: ArtifactKind::Widget,
            name: "Seeded".into(),
            icon: None,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>Seed</h1>".to_vec()))]),
            initial_state: Some(json!({"count": 0})),
            idempotency_key: None,
        },
        |_| Ok(()),
    )
    .await
    .unwrap()
    .summary
    .id;

    let asks = AgentGateway::new(gateway.clone(), by);
    assert_eq!(gateway.index().skill_source(&shop), None);
    let mut before = desk.bench.settings_and_secrets();
    for what in every_request(
        project,
        by,
        seeded_artifact,
        seeded_automation,
        seeded_run,
        automation_thread,
    ) {
        let is_a_wanted_skill = matches!(what, WorkerRequest::WantSkill(_));
        let is_update_space = matches!(what, WorkerRequest::UpdateSpace(_));
        let is_refused = matches!(&what, WorkerRequest::Thread(worker_rpc::Thread { command, .. }) if !is_for_agents(command));
        let said = format!("{what:?}");
        let answer = soon(answers(&asks, what)).await;
        match is_refused {
            true => {
                let why = answer.unwrap_err().to_string();
                assert!(why.contains("an agent can't do that"), "{said}: {why}");
            }
            false => assert!(answer.is_ok(), "{said} went only halfway: {answer:?}"),
        }
        let now = desk.bench.settings_and_secrets();
        if is_a_wanted_skill {
            let (from, which) = wanted.next().unwrap();
            for ((before, _), (now, _)) in before.iter_mut().zip(&now) {
                let at_ms = now.asked_skills[&from][which].at_ms;
                let asked = before.asks_for_skill(from.clone(), which, at_ms);
                assert_eq!(asked, AskedFor::TheFirstTime);
            }
        }
        if is_update_space {
            before[1]
                .0
                .spaces
                .get_mut(&space())
                .unwrap()
                .linked_projects
                .insert(project);
        }
        assert_eq!(now, before, "{said}");
    }
    assert_eq!(wanted.next(), None);
    let found = gateway.index().skill_source(&shop).cloned().unwrap();
    assert_eq!(found.skills[0].id, REFUNDS, "it was looked up there");
}

#[tokio::test]
async fn no_request_of_a_worker_changes_a_setting_or_a_key() {
    changes_no_setting_or_key(false).await;
}

#[tokio::test]
async fn no_request_of_the_gateways_own_device_changes_a_setting_or_a_key() {
    changes_no_setting_or_key(true).await;
}
