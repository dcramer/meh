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
    git_proxy::GitProxy,
    habitat::{
        ExportError, ExportLimits, ExportedFile, Habitat, NewTree, OnUnsaved, Pushed, Question,
        Reply, Repos, Restored, StagedDeletion, WorktreeStatus,
        worktree::{self, Within, Worktree, why_off_its_own},
    },
    private::remove,
    repository::{
        self, ForAgents, Toward, agent_worktree_include_files, for_agents, worktree_include_files,
    },
    runner::{NoAnswer, Runtime},
    worker::WorkerError,
};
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
pub struct Lodging {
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
    pub lodging: Lodging,
}

const ANSWERS_WITHIN: Duration = Duration::from_secs(10 * 60);
const MOST_TRIES_TO_COME_HOME: usize = 5;
const ASKED_WHILE_IT_RESTS: [Question; 2] = [Question::LastWorkedIn, Question::IsUntouched];

pub(super) type Outcome<T> = Result<T, WorkerError>;

fn agent(error: impl ToString) -> WorkerError {
    WorkerError::Agent(error.to_string())
}

pub struct NewSandbox {
    pub room: SandboxLayout,
    pub stores: PathBuf,
    pub git_proxy: Option<GitProxy>,
}

impl NewSandbox {
    pub fn make(self, new: &NewTree) -> Outcome<(Worktree, Lodging)> {
        let Self {
            room,
            stores,
            git_proxy,
        } = self;
        let repository =
            super::refused::github_repository_of(&new.repo, &new.from).map_err(agent)?;
        let store = store::store_of(&stores, &repository);
        if let Err(error) = store::bring_up_to_date(&store, &new.repo, git_proxy.as_ref()) {
            if !store.exists() {
                return Err(error.into());
            }
            tracing::warn!("exception.message" = %error, "a sandbox starts from what's known");
        }
        room.remove()
            .and_then(|()| room.create_dirs())
            .map_err(agent)?;
        let made = clone::create(&clone::New {
            store: &store,
            repo: &new.repo,
            root: &new.root,
            git: &room.git_dir(),
            title: &new.title,
            from: &new.from,
        });
        let tree = made.inspect_err(|_| {
            let _ = room.remove();
        })?;
        let lodging = Lodging {
            room,
            store,
            repository,
        };
        Ok((tree, lodging))
    }
}

impl Sandbox {
    pub(super) async fn inside<T: DeserializeOwned>(&self, what: SandboxAction) -> Outcome<T> {
        Ok(self.asks(what).await?)
    }

    pub(super) async fn asks<T: DeserializeOwned>(
        &self,
        what: SandboxAction,
    ) -> Result<T, NoAnswer> {
        let tree = self.tree.clone();
        let request = self
            .runtime
            .ask_room(self.thread, SandboxRequest { tree, what });
        let said = timeout(ANSWERS_WITHIN, request).await;
        let said = said.map_err(|_| "the sandbox doesn't answer".to_owned())?;
        serde_json::from_value(said?).map_err(|error| error.to_string().into())
    }

    fn is_awake(&self) -> bool {
        self.runtime.rooms_awake().contains(&self.thread)
    }

    fn has_last_said(&self) -> Option<CachedStatus> {
        match self.is_awake() {
            true => None,
            false => self.lodging.room.read_cached_status(),
        }
    }

    async fn says_its_last(&self) -> Outcome<CachedStatus> {
        let look = self.inside(SandboxAction::Look).await?;
        let mut answers = vec![];
        for question in ASKED_WHILE_IT_RESTS {
            let action = SandboxAction::Question {
                question: question.clone(),
            };
            answers.push((question, self.inside(action).await?));
        }
        Ok(CachedStatus { answers, look })
    }

    async fn in_repo<T, E>(
        &self,
        work: impl FnOnce(&Path, &Self) -> Result<T, E> + Send + 'static,
    ) -> Outcome<T>
    where
        T: Send + 'static,
        E: Into<WorkerError> + Send + 'static,
    {
        let its = self.clone();
        meh_telemetry::blocking(move || {
            let repo = its.repos.repo_of(its.thread)?;
            work(&repo, &its).map_err(E::into)
        })
        .await?
    }

    async fn brings_home(&self) -> Outcome<String> {
        for _ in 0..MOST_TRIES_TO_COME_HOME {
            let starts_from = self.in_repo(|repo, its| {
                let was = commits::last_home(repo, &its.tree.branch).map_err(agent)?;
                Ok::<_, WorkerError>((was, store::tips(&its.lodging.store)?))
            });
            let (was, known) = starts_from.await?;
            let packed: Packed = self.inside(SandboxAction::Pack { known }).await?;
            let taken = self.in_repo(move |repo, its| {
                let (store, branch) = (&its.lodging.store, &its.tree.branch);
                match commits::take_in(store, repo, branch, &was, &packed) {
                    Ok(()) => Ok(Some(packed.commit)),
                    Err(commits::NotTaken::Outrun(_)) => Ok(None),
                    Err(error) => Err(agent(error)),
                }
            });
            if let Some(commit) = taken.await? {
                return Ok(commit);
            }
        }
        let branch = &self.tree.branch;
        Err(agent(format!(
            "{branch} keeps changing while its commits are brought over"
        )))
    }

    async fn brings_home_whats_left(&self, has_folder: bool) -> Outcome<()> {
        let git = self.lodging.room.git_dir();
        let mut its = self.clone();
        if !has_folder || !self.is_there() {
            if !git.exists() || self.lodging.room.no_extra_work_marker().exists() {
                return Ok(());
            }
            its.tree.path = git;
        }
        let Err(error) = its.brings_home().await else {
            return Ok(());
        };
        tracing::warn!("exception.message" = %error, "a sandbox's last commits get a branch of their own");
        let known = self.in_repo(|_, its| store::tips(&its.lodging.store));
        let known = known.await?;
        let packed: Packed = its.inside(SandboxAction::Pack { known }).await?;
        self.in_repo(move |repo, its| {
            let (store, branch) = (&its.lodging.store, &its.tree.branch);
            commits::take_in_beside(store, repo, branch, &packed).map_err(agent)
        })
        .await
    }

    async fn goes(&self, has_folder: bool) -> Outcome<()> {
        let ended = self.runtime.end_room(self.thread).await;
        ended.map_err(WorkerError::Agent)?;
        self.in_repo(move |repo, its| {
            clone::discard(repo, &its.tree, has_folder)?;
            its.lodging.room.remove().map_err(agent)
        })
        .await
    }

    async fn asks_what_was_pushed(
        &self,
        gateway_client: Option<GatewayClient>,
    ) -> Outcome<Option<String>> {
        let git_proxy = match gateway_client {
            Some(gateway_client) => {
                let repo = self
                    .in_repo(|repo, _| Ok::<_, WorkerError>(repo.to_owned()))
                    .await?;
                GitProxy::start(gateway_client, &repo, Toward::Fetching).await
            }
            None => None,
        };
        self.in_repo(move |repo, its| {
            commits::was_pushed(repo, &its.tree.branch, git_proxy.as_ref()).map_err(agent)
        })
        .await
    }

    async fn name(&self, title: &str) -> Outcome<Option<String>> {
        let question = Question::Folder(InFolder::Branch);
        let now: Option<String> = self.inside(SandboxAction::Question { question }).await?;
        let own = &self.tree.branch;
        let to = match now {
            Some(now) if now == *own => {
                let question = Question::IsUntouched;
                let is_untouched: bool = self.inside(SandboxAction::Question { question }).await?;
                if !is_untouched {
                    return Ok(None);
                }
                let title = title.to_owned();
                let named = self
                    .in_repo(move |repo, its| worktree::free_name(repo, &its.tree.branch, &title));
                let Some(to) = named.await? else {
                    return Ok(None);
                };
                self.renames_inside(own, &to).await?;
                to
            }
            Some(now) if worktree::is_named_after(title, own, &now) => now,
            _ => return Ok(None),
        };
        let renamed = to.clone();
        let done = self.in_repo(move |repo, its| clone::rename(repo, &its.tree.branch, &renamed));
        if let Err(error) = done.await {
            self.renames_inside(&to, own).await?;
            return Err(error);
        }
        Ok(Some(to))
    }

    async fn renames_inside(&self, from: &str, to: &str) -> Outcome<()> {
        let rename = SandboxAction::Rename {
            from: from.to_owned(),
            to: to.to_owned(),
        };
        self.inside(rename).await
    }

    async fn save(&self, on_unsaved: OnUnsaved) -> Outcome<bool> {
        let nothing_else = self.lodging.room.no_extra_work_marker();
        let saved: Outcome<SaveResult> = self.inside(SandboxAction::Save { on_unsaved }).await;
        let saved = match saved {
            Err(error) if on_unsaved == OnUnsaved::GoAnyway => {
                tracing::warn!("exception.message" = %error, "a sandbox goes without its last word");
                remove(&nothing_else).map_err(agent)?;
                return Ok(true);
            }
            saved => saved?,
        };
        if !saved.is_saved {
            return Ok(false);
        }
        let is_home = match self.brings_home().await {
            Err(error) if on_unsaved != OnUnsaved::Save => {
                tracing::warn!("exception.message" = %error, "only a sandbox's own repository has its last commits");
                false
            }
            home => home.map(|_| true)?,
        };
        match is_home && saved.leaves_nothing_else {
            true => fs::write(nothing_else, "").map_err(agent)?,
            false => remove(&nothing_else).map_err(agent)?,
        }
        Ok(true)
    }
}

impl Habitat for Sandbox {
    fn is_there(&self) -> bool {
        self.tree.path.join(".git").symlink_metadata().is_ok()
    }

    fn is_away(&self) -> bool {
        !self.is_there()
    }

    fn answers_at_once(&self) -> bool {
        self.is_there() && self.is_awake()
    }

    fn runs_in(&self) -> PathBuf {
        self.tree.path.clone()
    }

    fn opened(&self) -> Result<PathBuf, WorkerError> {
        Err(agent("that doesn't work in a sandbox yet"))
    }

    fn ask(&self, question: Question) -> Reply<'_, Value> {
        Box::pin(async move {
            let said = self.has_last_said().into_iter();
            let mut answers = said.flat_map(|said| said.answers);
            if let Some((_, answer)) = answers.find(|(asked, _)| *asked == question) {
                return Ok(answer);
            }
            self.inside(SandboxAction::Question { question }).await
        })
    }

    fn take_out(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>> {
        Box::pin(self.carries_out(path, limits))
    }

    fn look(&self) -> Reply<'_, WorktreeStatus> {
        Box::pin(async move {
            if !self.is_there() {
                return Ok(WorktreeStatus::CLEAN);
            }
            match self.has_last_said() {
                Some(said) => Ok(said.look),
                None => self.inside(SandboxAction::Look).await,
            }
        })
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        Box::pin(self.in_repo(|repo, its| -> Done<bool> {
            let has_nothing_else = its.lodging.room.no_extra_work_marker().exists();
            Ok(has_nothing_else && worktree::has_nothing_saved(repo, &its.tree)?)
        }))
    }

    fn comes_back_at(&self) -> Reply<'_, String> {
        Box::pin(async move {
            self.comes_home().await?;
            self.in_repo(|repo, its| worktree::saved_head_commit(repo, &its.tree))
                .await
        })
    }

    fn comes_home(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            match self.is_there() {
                true => self.brings_home().await.map(drop),
                false => Ok(()),
            }
        })
    }

    fn was_pushed(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, ()> {
        Box::pin(async move {
            self.comes_home().await?;
            self.asks_what_was_pushed(gateway_client).await.map(drop)
        })
    }

    fn push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed> {
        Box::pin(async move {
            let question = Question::CheckedOut;
            let is: Option<(String, Option<String>)> =
                self.inside(SandboxAction::Question { question }).await?;
            let own = &self.tree.branch;
            let why = is.and_then(|(_, on)| why_off_its_own(own, on.as_deref(), Within::ASandbox));
            if let Some(why) = why {
                return Err(agent(why));
            }
            let commit = self.brings_home().await?;
            let push = SandboxAction::Push {
                commit: commit.clone(),
            };
            let _: Value = self.inside(push).await?;
            let branch = self.tree.branch.clone();
            if self.asks_what_was_pushed(gateway_client).await? != Some(commit) {
                return Err(agent(format!("{branch} on GitHub isn't what was pushed")));
            }
            self.in_repo(move |repo, _| {
                let on_github =
                    |remote| github_repository(&repository::remote_called(repo, remote)?);
                Ok::<_, WorkerError>(Pushed {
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
            self.comes_home().await?;
            self.in_repo(|repo, its| repository::pack(repo, &its.tree.branch))
                .await
        })
    }

    fn hears_of(&self, branch: String) -> Reply<'_, ()> {
        Box::pin(async move {
            let name = branch.clone();
            let packed = self.in_repo(move |repo, its| {
                commits::pack_for_a_room(&its.lodging.store, repo, &branch).map_err(agent)
            });
            let packed = packed.await?;
            self.inside(SandboxAction::BringIn { packed, name }).await
        })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        Box::pin(async move {
            if self.answers_at_once() {
                self.comes_home().await?;
            }
            self.in_repo(|repo, its| {
                let at = worktree::saved_head_commit(repo, &its.tree)?;
                let copied = agent_worktree_include_files(repo, &its.tree.base)?;
                for_agents(repo.to_owned(), &at, &copied)
            })
            .await
        })
    }

    fn name_branch(&self, title: String) -> Reply<'_, Option<String>> {
        Box::pin(async move { self.name(&title).await })
    }

    fn copy_in(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            let from = self.lodging.room.shared_files_dir();
            let files = self.in_repo(|repo, its| {
                let files =
                    worktree_include_files(repo, &its.tree.base).map_err(WorkerError::from)?;
                let given = its.lodging.room.shared_files_dir();
                fs::create_dir_all(&given)
                    .and_then(|()| repository::copy(repo, &given, &files))
                    .map_err(|error| {
                        agent(format!("couldn't copy the project's files: {error}"))
                    })?;
                Ok::<_, WorkerError>(files)
            });
            let files = files.await?;
            self.inside(SandboxAction::CopyIn { from, files }).await
        })
    }

    fn rests(&self) -> Reply<'_, bool> {
        Box::pin(async move {
            if !self.is_awake() {
                return Ok(false);
            }
            if self.is_there() {
                let said = self.says_its_last().await?;
                self.lodging
                    .room
                    .write_cached_status(&said)
                    .map_err(agent)?;
            }
            let rests = self.runtime.rest_room(self.thread).await;
            if !matches!(rests, Ok(true)) {
                self.lodging.room.clear_cached_status().map_err(agent)?;
            }
            let rests = rests.map_err(WorkerError::Agent)?;
            Ok(rests)
        })
    }

    fn put_away(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>> {
        Box::pin(async move {
            if self.is_there() && !self.save(on_unsaved).await? {
                return Ok(None);
            }
            let ended = self.runtime.end_room(self.thread).await;
            ended.map_err(WorkerError::Agent)?;
            self.in_repo(move |repo, its| {
                let staged = clone::put_away(repo, &its.tree)?;
                its.lodging.room.cleanup_ephemeral();
                Ok::<_, WorkerError>(Some(staged))
            })
            .await
        })
    }

    fn restore(&self) -> Reply<'_, Restored> {
        Box::pin(async move {
            self.lodging.room.create_dirs().map_err(agent)?;
            remove(&self.lodging.room.no_extra_work_marker()).map_err(agent)?;
            let git = self.lodging.room.git_dir();
            let () = self.inside(SandboxAction::Restore { git }).await?;
            let is_back = self.in_repo(|repo, its| clone::is_back(repo, &its.tree));
            if let Err(error) = is_back.await {
                tracing::warn!("exception.message" = %error, "a sandbox is back, but not all its refs are");
            }
            Ok(Restored::AsItWas)
        })
    }

    fn has_come_back(&self) -> Reply<'_, bool> {
        Box::pin(async move {
            let its = (self as &dyn Habitat).checked_out().await?;
            Ok(its.is_some_and(|(_, on)| on.as_ref() == Some(&self.tree.branch)))
        })
    }

    fn expire(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            self.brings_home_whats_left(false).await?;
            self.in_repo(|repo, its| worktree::delete_saved_refs(repo, &its.tree))
                .await?;
            self.goes(false).await
        })
    }

    fn discard(&self, has_folder: bool) -> Reply<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.brings_home_whats_left(has_folder).await {
                tracing::warn!("exception.message" = %error, "a sandbox goes with commits that didn't come home");
            }
            self.goes(has_folder).await
        })
    }
}

#[cfg(test)]
mod tests;
