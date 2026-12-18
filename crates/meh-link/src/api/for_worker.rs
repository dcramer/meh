use super::{
    CloneFolders, Diagnosis, FoundAccount, FoundRepository, FoundServer, Hidden, Moved,
    TerminalAction, TerminalChunk, Unstarted, UsageReport,
};
use crate::{answer::requests, build::Build, load::LoadReport, pairing::Bytes, release::name};
use meh_proto::{
    id::{ProfileId, ProjectId, ThreadId},
    profile::{Harness, Model},
    skills::Skill,
};

requests! {
    #[serde(tag = "do", rename_all = "snake_case")]
    pub enum WorkerCommand {
        #[serde(alias = "find_repositories")]
        KnownRepositories {} => Vec<FoundRepository>;
        #[serde(alias = "find_clone_folders")]
        KnownCloneFolders {} => CloneFolders;
        LookForNew { path: String } => Unstarted;
        CloneTo { folder: Option<String> } => String;
        Checkout { project: ProjectId, path: String } => ();
        FindAccounts {} => Vec<FoundAccount>;
        FindServers {} => Vec<FoundServer>;
        UseAgent { harness: Harness, on: bool } => ();
        UpdateAgent { harness: Harness } => ();
        Models { profile: ProfileId } => Vec<Model>;
        Skills {
            profile: ProfileId,
            project: ProjectId,
            #[serde(default)]
            thread: Option<ThreadId>,
        } => Vec<Skill>;
        SetKey { harness: Harness, key: Hidden } => FoundAccount;
        SignIn {
            harness: Harness,
            #[serde(default)]
            profile: Option<ProfileId>,
        } => String;
        UseAgentPlatform { project: String, location: String } => FoundAccount;
        Usage { since_ms: u64 } => UsageReport;
        Load {} => LoadReport;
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
        CouldHost {} => Moved;
        CanReach { addresses: Vec<String> } => bool;
        Terminal { terminal: String, action: TerminalAction } => Option<TerminalChunk>;
    }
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
            Self::CloneTo(CloneTo { folder: Some(to) }) => {
                format!("chose {to} for cloned repositories")
            }
            Self::CloneTo(CloneTo { folder: None }) => {
                "chose meh's own folder for cloned repositories".into()
            }
            Self::SetKey(SetKey { harness, .. }) => {
                format!("added an API key for {}", harness.name())
            }
            Self::SignIn(SignIn { harness, .. }) => {
                format!("started signing in to {}", harness.name())
            }
            Self::UseAgentPlatform(UseAgentPlatform { project, .. }) => {
                format!("used Google Cloud's {project} for Antigravity")
            }
            Self::UseAgent(UseAgent { harness, on: true }) => format!("added {}", harness.name()),
            Self::UseAgent(UseAgent { harness, on: false }) => {
                format!("removed {}", harness.name())
            }
            Self::UpdateAgent(UpdateAgent { harness }) => format!("updated {}", harness.name()),
            Self::Update(_) => "started a newer version of meh".into(),
            Self::TakeBuild(TakeBuild { build }) => format!("sent meh {}", name(&build.version)),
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
            | Self::FindServers(_)
            | Self::Models(_)
            | Self::Skills(_)
            | Self::DebugReport(_)
            | Self::Diagnose(_)
            | Self::LookForUpdate(_)
            | Self::TakePart(_)
            | Self::CouldHost(_)
            | Self::CanReach(_)
            | Self::Load(_)
            | Self::Usage(_) => return None,
        })
    }

    pub fn is_ongoing(&self) -> bool {
        matches!(self, Self::Terminal(_))
    }
}
