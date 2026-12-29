mod exported_file;
mod folder;
mod host;
mod question;
pub mod sandbox;
mod search;
#[cfg(test)]
mod tests;
mod worktree;

use crate::{
    adapter,
    gateway_client::GatewayClient,
    repository::{self, ForAgents},
    worker::WorkerError,
};
pub use exported_file::{
    ExportError, ExportLimits, ExportedFile, expand_home, is_procfs, read_up_to,
};
pub use folder::Folder;
pub use host::Host;
use meh_link::api::Commits;
use meh_proto::{
    event::FileChange, folder::Look as InFolder, id::ThreadId, remote::github_repository,
};
pub use question::{
    LARGEST_SHOWN, Question, cant_show, file_stamp, in_wsl, is_external_spelling, is_home_path,
    read_file, resolve_in_folder, sniff_mime, sniff_mime_of, within, without_line,
};
pub use sandbox::{NewSandbox, SandboxInstance};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    ops::Deref,
    path::{Path, PathBuf},
    sync::RwLockReadGuard,
};
pub use worktree::{
    Counted, MadeSince, OnUnsaved, PutAwayTree, StagedDeletion, Worktree, WorktreeStatus,
    cleanup_staged_deletions, delete, drop_merged, has_any_of, slug, start_chat, where_it_ended,
};
#[cfg(test)]
pub(crate) use worktree::{
    Project, STAGED_DELETE_PREFIX, checked_out, create, discard, has_nothing_saved, inspect,
    prepare_removal, restore, thread_branch_tip_or_saved_head,
};

type Reply<'a, T> = adapter::Reply<'a, T, WorkerError>;

pub trait Habitat: Send + Sync {
    fn exists(&self) -> bool;
    fn needs_sandbox_restore(&self) -> bool;
    fn is_ready_for_live_queries(&self) -> bool;
    fn runs_in(&self) -> PathBuf;
    fn opened(&self) -> Result<PathBuf, WorkerError>;
    fn ask(&self, question: Question) -> Reply<'_, Value>;
    fn export_file(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>>;

    fn worktree_status(&self) -> Reply<'_, WorktreeStatus>;
    fn has_nothing_saved(&self) -> Reply<'_, bool>;
    fn thread_branch_tip_or_saved_head(&self) -> Reply<'_, String>;
    fn sync_to_repo(&self) -> Reply<'_, ()>;
    fn sync_after_push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, ()>;
    fn push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed>;
    fn pack(&self) -> Reply<'_, Commits>;
    fn import_branch(&self, branch: String) -> Reply<'_, ()>;
    fn for_agents(&self) -> Reply<'_, ForAgents>;
    fn name_branch(&self, title: String) -> Reply<'_, Option<String>>;
    fn copy_included_files(&self) -> Reply<'_, ()>;

    fn close_if_idle(&self) -> Reply<'_, bool>;
    fn prepare_removal(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>>;
    fn restore(&self) -> Reply<'_, Restored>;
    fn checkout_matches_expectations(&self) -> Reply<'_, bool>;
    fn expire(&self) -> Reply<'_, ()>;
    fn discard(&self, has_folder: bool) -> Reply<'_, ()>;
}

impl dyn Habitat {
    pub async fn changes(&self) -> Result<Vec<FileChange>, WorkerError> {
        self.answer(Question::Folder(InFolder::Changes)).await
    }

    pub async fn last_worked_in_ms(&self) -> Result<u64, WorkerError> {
        self.answer(Question::LastWorkedIn).await
    }

    pub async fn is_untouched(&self) -> Result<bool, WorkerError> {
        self.answer(Question::IsUntouched).await
    }

    pub async fn checked_out(&self) -> Result<Option<(String, Option<String>)>, WorkerError> {
        self.answer(Question::CheckedOut).await
    }

    pub async fn made_since(
        &self,
        counted: Counted,
        until_ms: Option<u64>,
    ) -> Result<Option<MadeSince>, WorkerError> {
        self.answer(Question::MadeSince { counted, until_ms }).await
    }

    pub async fn commit_all(&self, why: &str) -> Result<(), WorkerError> {
        let why = why.to_owned();
        self.answer(Question::CommitAll { why }).await
    }

    async fn answer<T: DeserializeOwned>(&self, question: Question) -> Result<T, WorkerError> {
        let said = self.ask(question).await?;
        serde_json::from_value(said).map_err(|error| WorkerError::Agent(error.to_string()))
    }
}

pub struct Pushed {
    pub branch: String,
    pub origin: Option<String>,
    pub upstream: Option<String>,
    pub without_the_gateway: Vec<String>,
}

impl Pushed {
    fn new(repo: &Path, branch: String, without_the_gateway: Vec<String>) -> Self {
        let on_github = |remote| github_repository(&repository::remote_called(repo, remote)?);
        Self {
            branch,
            origin: on_github("origin"),
            upstream: on_github("upstream"),
            without_the_gateway,
        }
    }
}

pub enum Restored {
    AsItWas,
    StartedOver(Worktree),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LivesIn {
    #[default]
    Host,
    Folder,
    Space,
    Sandbox(SandboxInstance),
}

impl LivesIn {
    pub fn is_plain_folder(&self) -> bool {
        matches!(self, Self::Folder | Self::Space)
    }
}

pub struct NewTree {
    pub repo: PathBuf,
    pub root: PathBuf,
    pub title: String,
    pub from: String,
}

pub fn make(
    new: &NewTree,
    sandbox: Option<NewSandbox>,
) -> Result<(Worktree, LivesIn), WorkerError> {
    if let Some(sandbox) = sandbox {
        let (tree, instance) = sandbox.create(new)?;
        return Ok((tree, LivesIn::Sandbox(instance)));
    }
    let tree = worktree::create(&new.repo, &new.root, &new.title, &new.from)?;
    Ok((tree, LivesIn::Host))
}

pub fn open_folder(folder: &Path) -> Result<Worktree, WorkerError> {
    if !folder.is_dir() {
        return Err(WorkerError::Agent(format!(
            "{} isn't there anymore",
            folder.display()
        )));
    }
    Ok(Worktree {
        path: folder.to_owned(),
        branch: String::new(),
        base: String::new(),
    })
}

pub fn measured(tree: &Worktree) -> PathBuf {
    tree.path.clone()
}

pub trait Repos: Send + Sync {
    fn repo_of(&self, thread: ThreadId) -> Result<Repo<'_>, WorkerError>;
}

pub struct Repo<'a> {
    path: PathBuf,
    _stays: RwLockReadGuard<'a, ()>,
}

impl<'a> Repo<'a> {
    pub fn while_it_stays(path: PathBuf, _stays: RwLockReadGuard<'a, ()>) -> Self {
        Self { path, _stays }
    }
}

impl Deref for Repo<'_> {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}
