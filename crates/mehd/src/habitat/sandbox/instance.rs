use super::{
    clone, commits,
    layout::{CachedStatus, SandboxLayout},
    objects::Packed,
    requests::{SandboxAction, SandboxRequest, SaveResult},
    store,
};
use crate::{
    gateway_client::GatewayClient,
    git::Result as Done,
    git_proxy::{GitProxy, ProxyUse},
    habitat::{
        ExportError, ExportLimits, ExportedFile, Habitat, NewTree, OnUnsaved, Pushed, Question,
        Reply, Repos, Restored, StagedDeletion, WorktreeStatus,
        worktree::{self, Within, Worktree, why_off_its_own},
    },
    repository::{
        self, ForAgents, Toward, agent_worktree_include_files, for_agents, worktree_include_files,
    },
    runner::{NoAnswer, Runtime},
    worker::WorkerError,
};
use meh_daemon_common::private::remove;
use meh_link::api::Commits;
use meh_proto::{folder::Look as InFolder, id::ThreadId, remote::github_repository};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SandboxInstance {
    pub room: SandboxLayout,
    pub store: PathBuf,
    pub repository: String,
}

#[derive(Clone)]
pub struct Sandbox {
    pub thread: ThreadId,
    pub repos: Arc<dyn Repos>,
    pub runtime: Arc<dyn Runtime>,
    pub tree: Worktree,
    pub instance: SandboxInstance,
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_SYNC_ATTEMPTS: usize = 5;
const CACHED_IDLE_QUESTIONS: [Question; 2] = [Question::LastWorkedIn, Question::IsUntouched];

pub(super) type Outcome<T> = Result<T, WorkerError>;

fn agent_error(error: impl ToString) -> WorkerError {
    WorkerError::Agent(error.to_string())
}

pub struct NewSandbox {
    pub layout: SandboxLayout,
    pub stores: PathBuf,
    pub git_proxy: Option<GitProxy>,
}

impl NewSandbox {
    pub fn create(self, new: &NewTree) -> Outcome<(Worktree, SandboxInstance)> {
        let Self {
            layout,
            stores,
            git_proxy,
        } = self;
        let repository =
            super::refused::github_repository_of(&new.repo, &new.from).map_err(agent_error)?;
        let store = store::store_of(&stores, &repository);
        if let Err(error) = store::bring_up_to_date(&store, &new.repo, git_proxy.as_ref()) {
            if !store.exists() {
                return Err(error.into());
            }
            tracing::warn!("exception.message" = %error, "a sandbox starts from what's known");
        }
        layout
            .remove()
            .and_then(|()| layout.create_dirs())
            .map_err(agent_error)?;
        let made = clone::create(&clone::New {
            store: &store,
            repo: &new.repo,
            root: &new.root,
            git: &layout.git_dir(),
            title: &new.title,
            from: &new.from,
        });
        let tree = made.inspect_err(|_| {
            let _ = layout.remove();
        })?;
        let instance = SandboxInstance {
            room: layout,
            store,
            repository,
        };
        Ok((tree, instance))
    }
}

impl Sandbox {
    pub(super) async fn request<T: DeserializeOwned>(&self, what: SandboxAction) -> Outcome<T> {
        Ok(self.send_request(what).await?)
    }

    pub(super) async fn send_request<T: DeserializeOwned>(
        &self,
        what: SandboxAction,
    ) -> Result<T, NoAnswer> {
        let tree = self.tree.clone();
        let request = self
            .runtime
            .sandbox_request(self.thread, SandboxRequest { tree, what });
        let reply = timeout(REQUEST_TIMEOUT, request).await;
        let reply = reply.map_err(|_| "the sandbox doesn't answer".to_owned())?;
        serde_json::from_value(reply?).map_err(|error| error.to_string().into())
    }

    fn is_running(&self) -> bool {
        self.runtime.running_sandboxes().contains(&self.thread)
    }

    fn cached_status(&self) -> Option<CachedStatus> {
        match self.is_running() {
            true => None,
            false => self.instance.room.read_cached_status(),
        }
    }

    async fn capture_idle_status(&self) -> Outcome<CachedStatus> {
        let status = self.request(SandboxAction::Look).await?;
        let mut answers = vec![];
        for question in CACHED_IDLE_QUESTIONS {
            let action = SandboxAction::Question {
                question: question.clone(),
            };
            answers.push((question, self.request(action).await?));
        }
        Ok(CachedStatus {
            answers,
            look: status,
        })
    }

    async fn in_repo<T, E>(
        &self,
        work: impl FnOnce(&Path, &Self) -> Result<T, E> + Send + 'static,
    ) -> Outcome<T>
    where
        T: Send + 'static,
        E: Into<WorkerError> + Send + 'static,
    {
        let sandbox = self.clone();
        meh_telemetry::blocking(move || {
            let repo = sandbox.repos.repo_of(sandbox.thread)?;
            work(&repo, &sandbox).map_err(E::into)
        })
        .await?
    }

    async fn sync_commits_to_repo(&self) -> Outcome<String> {
        for _ in 0..MAX_SYNC_ATTEMPTS {
            let baseline = self.in_repo(|repo, sandbox| {
                let last_synced =
                    commits::last_home(repo, &sandbox.tree.branch).map_err(agent_error)?;
                Ok::<_, WorkerError>((last_synced, store::tips(&sandbox.instance.store)?))
            });
            let (last_synced, known) = baseline.await?;
            let packed: Packed = self.request(SandboxAction::Pack { known }).await?;
            let applied = self.in_repo(move |repo, sandbox| {
                let (store, branch) = (&sandbox.instance.store, &sandbox.tree.branch);
                match commits::take_in(store, repo, branch, &last_synced, &packed) {
                    Ok(()) => Ok(Some(packed.commit)),
                    Err(commits::NotTaken::Outrun(_)) => Ok(None),
                    Err(error) => Err(agent_error(error)),
                }
            });
            if let Some(commit) = applied.await? {
                return Ok(commit);
            }
        }
        let branch = &self.tree.branch;
        Err(agent_error(format!(
            "{branch} keeps changing while its commits are brought over"
        )))
    }

    async fn sync_remaining_commits(&self, has_folder: bool) -> Outcome<()> {
        let git = self.instance.room.git_dir();
        let mut sandbox = self.clone();
        if !has_folder || !self.exists() {
            if !git.exists() || self.instance.room.no_extra_work_marker().exists() {
                return Ok(());
            }
            sandbox.tree.path = git;
        }
        let Err(error) = sandbox.sync_commits_to_repo().await else {
            return Ok(());
        };
        tracing::warn!("exception.message" = %error, "a sandbox's last commits get a branch of their own");
        let known = self.in_repo(|_, sandbox| store::tips(&sandbox.instance.store));
        let known = known.await?;
        let packed: Packed = sandbox.request(SandboxAction::Pack { known }).await?;
        self.in_repo(move |repo, sandbox| {
            let (store, branch) = (&sandbox.instance.store, &sandbox.tree.branch);
            commits::take_in_beside(store, repo, branch, &packed).map_err(agent_error)
        })
        .await
    }

    async fn teardown(&self, has_folder: bool) -> Outcome<()> {
        let ended = self.runtime.stop_sandbox(self.thread).await;
        ended.map_err(WorkerError::Agent)?;
        self.in_repo(move |repo, sandbox| {
            clone::discard(repo, &sandbox.tree, has_folder)?;
            sandbox.instance.room.remove().map_err(agent_error)
        })
        .await
    }

    async fn fetch_pushed_head(
        &self,
        gateway_client: Option<GatewayClient>,
    ) -> Outcome<Option<String>> {
        let git_proxy = match gateway_client {
            Some(gateway_client) => {
                let repo = self
                    .in_repo(|repo, _| Ok::<_, WorkerError>(repo.to_owned()))
                    .await?;
                GitProxy::start(gateway_client, &repo, Toward::Fetching, ProxyUse::Always).await
            }
            None => None,
        };
        self.in_repo(move |repo, sandbox| {
            commits::was_pushed(repo, &sandbox.tree.branch, git_proxy.as_ref()).map_err(agent_error)
        })
        .await
    }

    async fn rename_branch_if_untouched(&self, title: &str) -> Outcome<Option<String>> {
        let question = Question::Folder(InFolder::Branch);
        let current: Option<String> = self.request(SandboxAction::Question { question }).await?;
        let own = &self.tree.branch;
        let to = match current {
            Some(current) if current == *own => {
                let question = Question::IsUntouched;
                let is_untouched: bool = self.request(SandboxAction::Question { question }).await?;
                if !is_untouched {
                    return Ok(None);
                }
                let title = title.to_owned();
                let named = self.in_repo(move |repo, sandbox| {
                    worktree::free_name(repo, &sandbox.tree.branch, &title)
                });
                let Some(to) = named.await? else {
                    return Ok(None);
                };
                self.rename_branch_in_sandbox(own, &to).await?;
                to
            }
            Some(current) if worktree::is_named_after(title, own, &current) => current,
            _ => return Ok(None),
        };
        let renamed = to.clone();
        let done =
            self.in_repo(move |repo, sandbox| clone::rename(repo, &sandbox.tree.branch, &renamed));
        if let Err(error) = done.await {
            self.rename_branch_in_sandbox(&to, own).await?;
            return Err(error);
        }
        Ok(Some(to))
    }

    async fn rename_branch_in_sandbox(&self, from: &str, to: &str) -> Outcome<()> {
        let rename = SandboxAction::Rename {
            from: from.to_owned(),
            to: to.to_owned(),
        };
        self.request(rename).await
    }

    async fn prepare_for_removal(&self, on_unsaved: OnUnsaved) -> Outcome<bool> {
        let marker = self.instance.room.no_extra_work_marker();
        let saved: Outcome<SaveResult> = self.request(SandboxAction::Save { on_unsaved }).await;
        let saved = match saved {
            Err(error) if on_unsaved == OnUnsaved::GoAnyway => {
                tracing::warn!("exception.message" = %error, "a sandbox goes without its last word");
                remove(&marker).map_err(agent_error)?;
                return Ok(true);
            }
            saved => saved?,
        };
        if !saved.is_saved {
            return Ok(false);
        }
        let synced = match self.sync_commits_to_repo().await {
            Err(error) if on_unsaved != OnUnsaved::Save => {
                tracing::warn!("exception.message" = %error, "only a sandbox's own repository has its last commits");
                false
            }
            synced => synced.map(|_| true)?,
        };
        match synced && saved.leaves_nothing_else {
            true => fs::write(marker, "").map_err(agent_error)?,
            false => remove(&marker).map_err(agent_error)?,
        }
        Ok(true)
    }
}

impl Habitat for Sandbox {
    fn exists(&self) -> bool {
        self.tree.path.join(".git").symlink_metadata().is_ok()
    }

    fn needs_sandbox_restore(&self) -> bool {
        !self.exists()
    }

    fn is_ready_for_live_queries(&self) -> bool {
        self.exists() && self.is_running()
    }

    fn runs_in(&self) -> PathBuf {
        self.tree.path.clone()
    }

    fn opened(&self) -> Result<PathBuf, WorkerError> {
        Err(agent_error("that doesn't work in a sandbox yet"))
    }

    fn ask(&self, question: Question) -> Reply<'_, Value> {
        Box::pin(async move {
            let cached = self.cached_status().into_iter();
            let mut answers = cached.flat_map(|cached| cached.answers);
            if let Some((_, answer)) = answers.find(|(asked, _)| *asked == question) {
                return Ok(answer);
            }
            self.request(SandboxAction::Question { question }).await
        })
    }

    fn export_file(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>> {
        Box::pin(self.carries_out(path, limits))
    }

    fn worktree_status(&self) -> Reply<'_, WorktreeStatus> {
        Box::pin(async move {
            if !self.exists() {
                return Ok(WorktreeStatus::NONE_UNSAVED);
            }
            match self.cached_status() {
                Some(cached) => Ok(cached.look),
                None => self.request(SandboxAction::Look).await,
            }
        })
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        Box::pin(self.in_repo(|repo, sandbox| -> Done<bool> {
            let no_extra = sandbox.instance.room.no_extra_work_marker().exists();
            Ok(no_extra && worktree::has_nothing_saved(repo, &sandbox.tree)?)
        }))
    }

    fn thread_branch_tip_or_saved_head(&self) -> Reply<'_, String> {
        Box::pin(async move {
            self.sync_to_repo().await?;
            self.in_repo(|repo, sandbox| {
                worktree::thread_branch_tip_or_saved_head(repo, &sandbox.tree)
            })
            .await
        })
    }

    fn sync_to_repo(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            match self.exists() {
                true => self.sync_commits_to_repo().await.map(drop),
                false => Ok(()),
            }
        })
    }

    fn sync_after_push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, ()> {
        Box::pin(async move {
            self.sync_to_repo().await?;
            self.fetch_pushed_head(gateway_client).await.map(drop)
        })
    }

    fn push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed> {
        Box::pin(async move {
            let question = Question::CheckedOut;
            let checked: Option<(String, Option<String>)> =
                self.request(SandboxAction::Question { question }).await?;
            let own = &self.tree.branch;
            let why =
                checked.and_then(|(_, on)| why_off_its_own(own, on.as_deref(), Within::ASandbox));
            if let Some(why) = why {
                return Err(agent_error(why));
            }
            let commit = self.sync_commits_to_repo().await?;
            let push = SandboxAction::Push {
                commit: commit.clone(),
            };
            let _: Value = self.request(push).await?;
            let branch = self.tree.branch.clone();
            if self.fetch_pushed_head(gateway_client).await? != Some(commit) {
                return Err(agent_error(format!(
                    "{branch} on GitHub isn't what was pushed"
                )));
            }
            self.in_repo(move |repo, _| {
                let on_github =
                    |remote| github_repository(&repository::remote_called(repo, remote)?);
                Ok::<_, WorkerError>(Pushed {
                    without_the_gateway: Vec::new(),
                    branch,
                    origin: on_github("origin"),
                    upstream: on_github("upstream"),
                })
            })
            .await
        })
    }

    fn pack(&self) -> Reply<'_, Commits> {
        Box::pin(async move {
            self.sync_to_repo().await?;
            self.in_repo(|repo, sandbox| repository::pack(repo, &sandbox.tree.branch))
                .await
        })
    }

    fn import_branch(&self, branch: String) -> Reply<'_, ()> {
        Box::pin(async move {
            let name = branch.clone();
            let packed = self.in_repo(move |repo, sandbox| {
                commits::pack_for_a_room(&sandbox.instance.store, repo, &branch)
                    .map_err(agent_error)
            });
            let packed = packed.await?;
            self.request(SandboxAction::BringIn { packed, name }).await
        })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        Box::pin(async move {
            if self.is_ready_for_live_queries() {
                self.sync_to_repo().await?;
            }
            self.in_repo(|repo, sandbox| {
                let commit = worktree::thread_branch_tip_or_saved_head(repo, &sandbox.tree)?;
                let copied = agent_worktree_include_files(repo, &sandbox.tree.base)?;
                for_agents(repo.to_owned(), &commit, &copied)
            })
            .await
        })
    }

    fn name_branch(&self, title: String) -> Reply<'_, Option<String>> {
        Box::pin(async move { self.rename_branch_if_untouched(&title).await })
    }

    fn copy_included_files(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            let from = self.instance.room.shared_files_dir();
            let files = self.in_repo(|repo, sandbox| {
                let files =
                    worktree_include_files(repo, &sandbox.tree.base).map_err(WorkerError::from)?;
                let shared = sandbox.instance.room.shared_files_dir();
                fs::create_dir_all(&shared)
                    .and_then(|()| repository::copy(repo, &shared, &files))
                    .map_err(|error| {
                        agent_error(format!("couldn't copy the project's files: {error}"))
                    })?;
                Ok::<_, WorkerError>(files)
            });
            let files = files.await?;
            self.request(SandboxAction::CopyIn { from, files }).await
        })
    }

    fn close_if_idle(&self) -> Reply<'_, bool> {
        Box::pin(async move {
            if !self.is_running() {
                return Ok(false);
            }
            if self.exists() {
                let status = self.capture_idle_status().await?;
                self.instance
                    .room
                    .write_cached_status(&status)
                    .map_err(agent_error)?;
            }
            let closed = self.runtime.close_idle_sandbox(self.thread).await;
            if !matches!(closed, Ok(true)) {
                self.instance
                    .room
                    .clear_cached_status()
                    .map_err(agent_error)?;
            }
            let closed = closed.map_err(WorkerError::Agent)?;
            Ok(closed)
        })
    }

    fn prepare_removal(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>> {
        Box::pin(async move {
            if self.exists() && !self.prepare_for_removal(on_unsaved).await? {
                return Ok(None);
            }
            let ended = self.runtime.stop_sandbox(self.thread).await;
            ended.map_err(WorkerError::Agent)?;
            self.in_repo(move |repo, sandbox| {
                let staged = clone::put_away(repo, &sandbox.tree)?;
                sandbox.instance.room.cleanup_ephemeral();
                Ok::<_, WorkerError>(Some(staged))
            })
            .await
        })
    }

    fn restore(&self) -> Reply<'_, Restored> {
        Box::pin(async move {
            self.instance.room.create_dirs().map_err(agent_error)?;
            remove(&self.instance.room.no_extra_work_marker()).map_err(agent_error)?;
            let git = self.instance.room.git_dir();
            let () = self.request(SandboxAction::Restore { git }).await?;
            let is_back = self.in_repo(|repo, sandbox| clone::is_back(repo, &sandbox.tree));
            if let Err(error) = is_back.await {
                tracing::warn!("exception.message" = %error, "a sandbox is back, but not all its refs are");
            }
            Ok(Restored::AsItWas)
        })
    }

    fn checkout_matches_expectations(&self) -> Reply<'_, bool> {
        Box::pin(async move {
            let checked = (self as &dyn Habitat).checked_out().await?;
            Ok(checked.is_some_and(|(_, on)| on.as_ref() == Some(&self.tree.branch)))
        })
    }

    fn expire(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            self.sync_remaining_commits(false).await?;
            self.in_repo(|repo, sandbox| worktree::delete_saved_refs(repo, &sandbox.tree))
                .await?;
            self.teardown(false).await
        })
    }

    fn discard(&self, has_folder: bool) -> Reply<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.sync_remaining_commits(has_folder).await {
                tracing::warn!("exception.message" = %error, "a sandbox goes with commits that didn't come home");
            }
            self.teardown(has_folder).await
        })
    }
}

#[cfg(test)]
mod tests;
