use super::{
    CloneFolders, Diagnosis, FoundAccount, FoundRepository, FoundServer, Hidden, Moved,
    TerminalAction, TerminalChunk, Unstarted,
    artifacts::{
        ArtifactBlobSelection, ArtifactLocation, CreateArtifactReply, CreateArtifactRequest,
        EditArtifactRequest, ListArtifactVersionsReply, ManageArtifactAction, MoveArtifactTarget,
        WorkerArtifactData, WorkerArtifactEdited, WorkerArtifactManaged,
        WorkerArtifactStateMutated,
    },
    connector_skills::{SkillFile, SkillToReview},
    extensions::ExtensionThere,
    profiles::Began,
    project_guide::ProjectGuide,
    spaces::{SpaceFiles, SpaceInputs, SpaceMemory},
};
use crate::{build::Build, habitat::HabitatKind, pairing::Bytes, rpc::requests};
use meh_proto::{
    artifact::StateMutation,
    compat_serde::PreserveUnknown,
    id::{ArtifactId, ProfileId, ProjectId, SpaceId, ThreadId},
    profile::{Harness, Model},
    skills::Skill,
    thread::ThreadTarget,
};

requests! {
    #[serde(tag = "do", rename_all = "snake_case")]
    pub enum WorkerCommand {
        KnownRepositories {} => Vec<FoundRepository>;
        KnownCloneFolders {} => CloneFolders;
        LookForNew { path: String } => Unstarted;
        CloneTo {
            folder: Option<String>,
            #[serde(default)]
            move_repos: bool,
        } => String;
        UseFolder {
            project: ProjectId,
            #[serde(default)]
            path: Option<String>,
            #[serde(default)]
            move_repo: bool,
        } => String;
        Checkout { project: ProjectId, path: String } => ();
        FindAccounts {} => PreserveUnknown<Vec<FoundAccount>>;
        FindServers {} => Vec<FoundServer>;
        UseAgent {
            harness: Harness,
            on: bool,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            again: bool,
        } => ();
        UpdateAgent { harness: Harness } => ();
        Models { profile: ProfileId } => Vec<Model>;
        Skills {
            profile: ProfileId,
            #[serde(flatten)]
            target: ThreadTarget,
            #[serde(default)]
            thread: Option<ThreadId>,
        } => Vec<Skill>;
        ReadGuide { project: ProjectId } => ProjectGuide;
        ReadGuidePart { project: ProjectId, sum: String, path: String } => SkillToReview;
        ReadGuideFile {
            project: ProjectId,
            sum: String,
            path: String,
            file: String,
        } => SkillFile;
        FindProjectIcon { project: ProjectId } => Option<Bytes>;
        SetKey { harness: Harness, key: Hidden } => FoundAccount;
        BeginAgentSignIn {
            id: u64,
            harness: Harness,
            profile: ProfileId,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            habitat: Option<HabitatKind>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            mark: Option<String>,
        } => Began;
        WhoSignedIn { id: u64 } => Option<FoundAccount>;
        UseAgentPlatform { project: String, location: String } => FoundAccount;
        DebugReport {} => String;
        Diagnose {} => Diagnosis;
        LookForUpdate {} => Option<String>;
        Update {} => ();
        TakeBuild { build: Build } => ();
        TakePart {
            at: u64,
            bytes: Bytes,
            #[serde(default)]
            packed: bool,
        } => bool;
        PullBuild { build: Build } => ();
        CouldHost {} => Moved;
        CanReach { addresses: Vec<String> } => bool;
        CheckExtension { extension: String } => Option<ExtensionThere>;
        CreateSpaceFolder { space: SpaceId, inputs: SpaceInputs } => ();
        DeleteSpaceFolder { space: SpaceId } => ();
        ReadSpaceMemory { space: SpaceId } => SpaceMemory;
        WriteSpaceMemory {
            space: SpaceId,
            text: String,
            expected_hash: String,
        } => SpaceMemory;
        ReadSpaceFiles { space: SpaceId, path: String } => SpaceFiles;
        WriteSpaceFile {
            space: SpaceId,
            path: String,
            bytes: Bytes,
        } => ();
        RemoveSpaceFile { space: SpaceId, path: String } => ();
        CreateArtifact {
            artifact: ArtifactId,
            location: ArtifactLocation,
            #[serde(default)]
            is_sandboxed: bool,
            request: Box<CreateArtifactRequest>,
        } => CreateArtifactReply;
        EditArtifact {
            #[serde(default)]
            caller_sandboxed: bool,
            request: Box<EditArtifactRequest>,
        } => WorkerArtifactEdited;
        ReadArtifact {
            artifact: ArtifactId,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            version: Option<u64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            known_state_rev: Option<u64>,
            #[serde(default)]
            include_state: bool,
            #[serde(default)]
            include_checkpoint: bool,
            #[serde(default)]
            blobs: ArtifactBlobSelection,
        } => WorkerArtifactData;
        ListArtifactVersions { artifact: ArtifactId } => ListArtifactVersionsReply;
        MutateArtifactState {
            artifact: ArtifactId,
            mutation: StateMutation,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            caller_thread: Option<ThreadId>,
            #[serde(default)]
            caller_sandboxed: bool,
        } => WorkerArtifactStateMutated;
        ManageArtifact {
            artifact: ArtifactId,
            action: ManageArtifactAction,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            actor_thread: Option<ThreadId>,
            #[serde(default)]
            actor_sandboxed: bool,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            move_target: Option<MoveArtifactTarget>,
        } => WorkerArtifactManaged;
        DeleteArtifact { artifact: ArtifactId } => ();
        Terminal { terminal: String, action: TerminalAction } => Option<TerminalChunk>;
    }
}

pub fn terminal_of_sign_in(id: u64) -> String {
    format!("sign-in-{id}")
}

impl WorkerCommand {
    pub fn method(&self) -> String {
        let command: &'static str = self.into();
        format!("worker/{command}")
    }

    pub fn describe(&self) -> Option<String> {
        Some(match self {
            Self::Checkout(Checkout { project, path }) => {
                format!("used {path} for project {project}")
            }
            Self::CloneTo(CloneTo { folder, move_repos }) => {
                let to = folder.as_deref().unwrap_or("meh's own folder");
                match move_repos {
                    true => format!("chose {to} for cloned repositories and moved them there"),
                    false => format!("chose {to} for cloned repositories"),
                }
            }
            Self::UseFolder(UseFolder {
                project,
                path,
                move_repo,
            }) => {
                let to = path
                    .as_deref()
                    .unwrap_or("the folder for cloned repositories");
                match move_repo {
                    true => format!("moved project {project} to {to}"),
                    false => format!("used {to} for project {project}"),
                }
            }
            Self::SetKey(SetKey { harness, .. }) => {
                format!("added an API key for {}", harness.name())
            }
            Self::BeginAgentSignIn(BeginAgentSignIn { harness, .. }) => {
                format!("started signing in to {}", harness.name())
            }
            Self::UseAgentPlatform(UseAgentPlatform { project, .. }) => {
                format!("used Google Cloud's {project}")
            }
            Self::UseAgent(UseAgent { harness, on, again }) => {
                let did = match (on, again) {
                    (false, _) => "removed",
                    (true, false) => "added",
                    (true, true) => "tried again to install",
                };
                format!("{did} {}", harness.name())
            }
            Self::UpdateAgent(UpdateAgent { harness }) => format!("updated {}", harness.name()),
            Self::CreateSpaceFolder(CreateSpaceFolder { inputs, .. }) => {
                format!("made the folder of the space {}", inputs.name)
            }
            Self::DeleteSpaceFolder(DeleteSpaceFolder { space }) => {
                format!("deleted the folder of space {space}")
            }
            Self::WriteSpaceMemory(WriteSpaceMemory { space, .. }) => {
                format!("changed the memory of space {space}")
            }
            Self::WriteSpaceFile(WriteSpaceFile { space, path, .. }) => {
                format!("put {path} in space {space}")
            }
            Self::RemoveSpaceFile(RemoveSpaceFile { space, path }) => {
                format!("deleted {path} from space {space}")
            }
            Self::CreateArtifact(CreateArtifact { request, .. }) => {
                format!("created artifact {}", request.name)
            }
            Self::EditArtifact(EditArtifact { request, .. }) => {
                format!("edited artifact {}", request.artifact)
            }
            Self::MutateArtifactState(MutateArtifactState { artifact, .. }) => {
                format!("updated state of artifact {artifact}")
            }
            Self::ManageArtifact(ManageArtifact { artifact, .. }) => {
                format!("managed artifact {artifact}")
            }
            Self::DeleteArtifact(DeleteArtifact { artifact }) => {
                format!("deleted artifact {artifact}")
            }
            Self::Update(_) => "started a newer version of meh".into(),
            Self::Terminal(Terminal {
                terminal,
                action: TerminalAction::Type { .. },
            }) => format!("typed in terminal {terminal}"),
            Self::Terminal(Terminal {
                terminal,
                action: TerminalAction::Close,
            }) => format!("closed terminal {terminal}"),
            Self::Terminal(Terminal {
                action: TerminalAction::Read | TerminalAction::Resize { .. },
                ..
            })
            | Self::KnownRepositories(_)
            | Self::KnownCloneFolders(_)
            | Self::LookForNew(_)
            | Self::FindAccounts(_)
            | Self::WhoSignedIn(_)
            | Self::FindServers(_)
            | Self::Models(_)
            | Self::Skills(_)
            | Self::ReadGuide(_)
            | Self::ReadGuidePart(_)
            | Self::ReadGuideFile(_)
            | Self::FindProjectIcon(_)
            | Self::DebugReport(_)
            | Self::Diagnose(_)
            | Self::LookForUpdate(_)
            | Self::TakeBuild(_)
            | Self::TakePart(_)
            | Self::PullBuild(_)
            | Self::CouldHost(_)
            | Self::CanReach(_)
            | Self::ReadSpaceMemory(_)
            | Self::ReadSpaceFiles(_)
            | Self::ReadArtifact(_)
            | Self::ListArtifactVersions(_)
            | Self::CheckExtension(_) => return None,
        })
    }

    pub fn is_ongoing(&self) -> bool {
        matches!(self, Self::Terminal(_))
    }
}
