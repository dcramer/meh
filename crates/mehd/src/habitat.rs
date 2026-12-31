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
    HabitatQuery, MAX_INLINE_FILE_BYTES, file_stamp, is_external_spelling, is_home_path, read_file,
    resolve_in_folder, resolve_within_root, sniff_mime, sniff_mime_of, strip_line_suffix,
    unpreviewable_file_size, windows_to_wsl_path,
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
    ArchivedWorktree, ChangedFile, CommitStatsCursor, CommitStatsResult, StagedDeletion,
    UnsavedPolicy, Worktree, WorktreeState, WorktreeStatus, branch_or_saved_ref,
    cleanup_staged_deletions, delete, drop_merged, repo_has_any_worktree_refs, slug, start_chat,
};
#[cfg(test)]
pub(crate) use worktree::{
    Project, STAGED_DELETE_PREFIX, checked_out, create as create_worktree, discard,
    has_nothing_saved, inspect, prepare_removal, restore, thread_branch_tip_or_saved_head,
};

type Reply<'a, T> = adapter::Reply<'a, T, WorkerError>;

pub trait Habitat: Send + Sync {
    fn exists(&self) -> bool;
    fn needs_sandbox_restore(&self) -> bool;
    fn is_ready_for_live_queries(&self) -> bool;
    fn work_dir(&self) -> PathBuf;
    fn host_path(&self) -> Result<PathBuf, WorkerError>;
    fn query(&self, query: HabitatQuery) -> Reply<'_, Value>;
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
    fn prepare_removal(&self, unsaved_policy: UnsavedPolicy) -> Reply<'_, Option<StagedDeletion>>;
    fn restore(&self) -> Reply<'_, Restored>;
    fn checkout_matches_expectations(&self) -> Reply<'_, bool>;
    fn expire(&self) -> Reply<'_, ()>;
    fn discard(&self, has_folder: bool) -> Reply<'_, ()>;
}

impl dyn Habitat {
    pub async fn changes(&self) -> Result<Vec<FileChange>, WorkerError> {
        self.query_json(HabitatQuery::Folder(InFolder::Changes))
            .await
    }

    pub async fn last_worked_in_ms(&self) -> Result<u64, WorkerError> {
        self.query_json(HabitatQuery::LastWorkedIn).await
    }

    pub async fn is_untouched(&self) -> Result<bool, WorkerError> {
        self.query_json(HabitatQuery::IsUntouched).await
    }

    pub async fn checked_out(&self) -> Result<Option<(String, Option<String>)>, WorkerError> {
        self.query_json(HabitatQuery::CheckedOut).await
    }

    pub async fn worktree_state(&self) -> Result<WorktreeState, WorkerError> {
        self.query_json(HabitatQuery::WorktreeState).await
    }

    pub async fn commit_stats_since(
        &self,
        cursor: CommitStatsCursor,
        until_ms: Option<u64>,
    ) -> Result<Option<CommitStatsResult>, WorkerError> {
        self.query_json(HabitatQuery::CommitStats { cursor, until_ms })
            .await
    }

    pub async fn commit_all(&self, message: &str) -> Result<(), WorkerError> {
        let message = message.to_owned();
        self.query_json(HabitatQuery::CommitAll { message }).await
    }

    async fn query_json<T: DeserializeOwned>(&self, query: HabitatQuery) -> Result<T, WorkerError> {
        let value = self.query(query).await?;
        serde_json::from_value(value).map_err(|error| WorkerError::Agent(error.to_string()))
    }
}

pub struct Pushed {
    pub branch: String,
    pub origin: Option<String>,
    pub upstream: Option<String>,
    pub direct_push_repos: Vec<String>,
}

impl Pushed {
    fn new(repo: &Path, branch: String, direct_push_repos: Vec<String>) -> Self {
        let on_github = |remote| github_repository(&repository::remote_called(repo, remote)?);
        Self {
            branch,
            origin: on_github("origin"),
            upstream: on_github("upstream"),
            direct_push_repos,
        }
    }
}

pub enum Restored {
    Existing,
    Recreated(Worktree),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "LivesIn"))]
#[serde(rename_all = "snake_case")]
pub enum HabitatLocation {
    #[default]
    Host,
    Folder,
    Space,
    Sandbox(SandboxInstance),
}

impl HabitatLocation {
    pub fn is_plain_folder(&self) -> bool {
        matches!(self, Self::Folder | Self::Space)
    }
}

pub struct NewWorktree {
    pub repo: PathBuf,
    pub root: PathBuf,
    pub title: String,
    pub from: String,
}

pub fn create(
    spec: &NewWorktree,
    sandbox: Option<NewSandbox>,
) -> Result<(Worktree, HabitatLocation), WorkerError> {
    if let Some(sandbox) = sandbox {
        let (tree, instance) = sandbox.create(spec)?;
        return Ok((tree, HabitatLocation::Sandbox(instance)));
    }
    let tree = worktree::create(&spec.repo, &spec.root, &spec.title, &spec.from)?;
    Ok((tree, HabitatLocation::Host))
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

pub fn worktree_path(tree: &Worktree) -> PathBuf {
    tree.path.clone()
}

pub trait RepoLookup: Send + Sync {
    fn repo_for(&self, thread: ThreadId) -> Result<Repo<'_>, WorkerError>;
}

pub struct Repo<'a> {
    path: PathBuf,
    _guard: RwLockReadGuard<'a, ()>,
}

impl<'a> Repo<'a> {
    pub fn guarded(path: PathBuf, _guard: RwLockReadGuard<'a, ()>) -> Self {
        Self { path, _guard }
    }
}

impl Deref for Repo<'_> {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}
