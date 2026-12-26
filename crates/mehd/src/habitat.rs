mod exported_file;
mod folder;
mod host;
mod question;
pub mod sandbox;
mod search;
#[cfg(test)]
mod tests;
mod worktree;

use crate::{adapter, gateway_client::GatewayClient, repository::ForAgents, worker::WorkerError};
pub use exported_file::{
    ExportError, ExportLimits, ExportedFile, expand_home, is_procfs, read_up_to,
};
pub use folder::Folder;
pub use host::Host;
use meh_link::api::Commits;
use meh_proto::{event::FileChange, folder::Look as InFolder, id::ThreadId};
pub use question::{
    LARGEST_SHOWN, Question, cant_show, in_wsl, is_external_spelling, is_home_path, read_file,
    sniff_mime, within, without_line,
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
    Project, checked_out, create, current_or_saved_head, discard, has_nothing_saved, inspect,
    prepare_removal, restore,
};

type Reply<'a, T> = adapter::Reply<'a, T, WorkerError>;

pub trait Habitat: Send + Sync {
    fn is_there(&self) -> bool;
    fn is_away(&self) -> bool;
    fn answers_at_once(&self) -> bool;
    fn runs_in(&self) -> PathBuf;
    fn opened(&self) -> Result<PathBuf, WorkerError>;
    fn ask(&self, question: Question) -> Reply<'_, Value>;
    fn take_out(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>>;

    fn look(&self) -> Reply<'_, WorktreeStatus>;
    fn has_nothing_saved(&self) -> Reply<'_, bool>;
    fn comes_back_at(&self) -> Reply<'_, String>;
    fn comes_home(&self) -> Reply<'_, ()>;
    fn was_pushed(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, ()>;
    fn push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed>;
    fn pack(&self) -> Reply<'_, Commits>;
    fn hears_of(&self, branch: String) -> Reply<'_, ()>;
    fn for_agents(&self) -> Reply<'_, ForAgents>;
    fn name_branch(&self, title: String) -> Reply<'_, Option<String>>;
    fn copy_in(&self) -> Reply<'_, ()>;

    fn rests(&self) -> Reply<'_, bool>;
    fn put_away(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>>;
    fn restore(&self) -> Reply<'_, Restored>;
    fn has_come_back(&self) -> Reply<'_, bool>;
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
    Sandbox(SandboxInstance),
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

pub fn open_folder(folder: &Path) -> Result<(Worktree, LivesIn), WorkerError> {
    if !folder.is_dir() {
        return Err(WorkerError::Agent(format!(
            "{} isn't there anymore",
            folder.display()
        )));
    }
    let tree = Worktree {
        path: folder.to_owned(),
        branch: String::new(),
        base: String::new(),
    };
    Ok((tree, LivesIn::Folder))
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
