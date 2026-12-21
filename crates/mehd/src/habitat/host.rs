use super::{
    Habitat, NotTaken, Pushed, PutAway, Question, Reply, Repos, Restored, Taken,
    taken::find_file,
    worktree::{self, Leaving, Look, OnUnsaved, Worktree},
};
use crate::{
    git,
    passage::Passage,
    repository::{self, ForAgents, Toward, for_agents},
    search_path,
    store::Local,
    way::Way,
    worker::WorkerError,
};
use meh_link::api::Commits;
use meh_proto::{id::ThreadId, remote::github_repository};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub struct Host {
    thread: ThreadId,
    repos: Arc<dyn Repos>,
    tree: Worktree,
    is_chat: bool,
}

impl Host {
    pub fn new(thread: ThreadId, repos: Arc<dyn Repos>, local: &Local) -> Self {
        Self {
            thread,
            repos,
            tree: local.worktree.clone(),
            is_chat: local.is_chat,
        }
    }

    fn does<T, E>(&self, work: impl FnOnce(&Self) -> Result<T, E> + Send + 'static) -> Reply<'_, T>
    where
        T: Send + 'static,
        E: Into<WorkerError> + Send + 'static,
    {
        let host = self.clone();
        Box::pin(
            async move { meh_telemetry::blocking(move || work(&host).map_err(E::into)).await? },
        )
    }

    fn in_repo<T, E>(
        &self,
        work: impl FnOnce(&Path, &Self) -> Result<T, E> + Send + 'static,
    ) -> Reply<'_, T>
    where
        T: Send + 'static,
        E: Into<WorkerError> + Send + 'static,
    {
        self.does(move |host| {
            let repo = host.repos.repo_of(host.thread)?;
            work(&repo, host).map_err(E::into)
        })
    }
}

impl Habitat for Host {
    fn is_there(&self) -> bool {
        self.tree.path.is_dir()
    }

    fn is_away(&self) -> bool {
        false
    }

    fn runs_in(&self) -> PathBuf {
        self.tree.path.clone()
    }

    fn opened(&self) -> Result<PathBuf, WorkerError> {
        Ok(self.tree.path.clone())
    }

    fn ask(&self, question: Question) -> Reply<'_, Value> {
        self.does(move |host| question.answer(&host.tree))
    }

    fn take_out(&self, file: String) -> Reply<'_, Result<Taken, NotTaken>> {
        self.does(move |host| {
            let found = find_file(&host.tree.path, &file);
            Ok::<_, WorkerError>(found.map(Taken::At))
        })
    }

    fn look(&self) -> Reply<'_, Look> {
        self.in_repo(|repo, host| worktree::look(repo, &host.tree))
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        self.in_repo(|repo, host| worktree::has_nothing_saved(repo, &host.tree))
    }

    fn comes_back_at(&self) -> Reply<'_, String> {
        self.in_repo(|repo, host| worktree::comes_back_at(repo, &host.tree))
    }

    fn comes_home(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn was_pushed(&self, _way: Option<Way>) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn push(&self, way: Option<Way>) -> Reply<'_, Pushed> {
        Box::pin(async move {
            let passage = match way {
                Some(way) => Passage::toward(way, &self.tree.path, Toward::Pushing).await,
                None => None,
            };
            search_path::now().await;
            self.does(move |host| push(&host.tree, passage.as_ref()))
                .await
        })
    }

    fn pack(&self) -> Reply<'_, Commits> {
        self.in_repo(|repo, host| repository::pack(repo, &host.tree.branch))
    }

    fn hears_of(&self, _branch: String) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        self.in_repo(|repo, host| {
            if host.is_chat && !repo.exists() {
                return Ok(ForAgents::default());
            }
            let at = worktree::comes_back_at(repo, &host.tree)?;
            for_agents(repo.to_owned(), &at, &[])
        })
    }

    fn name_branch(&self, title: String) -> Reply<'_, Option<String>> {
        self.in_repo(move |repo, host| worktree::name_branch(repo, &host.tree, &title))
    }

    fn copy_in(&self, files: Vec<String>) -> Reply<'_, ()> {
        self.in_repo(move |repo, host| {
            let copied = repository::copy(repo, &host.tree.path, &files);
            copied.map_err(|error| {
                WorkerError::Agent(format!("couldn't copy the project's files: {error}"))
            })
        })
    }

    fn rests(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn put_away(&self, how: PutAway) -> Reply<'_, Option<Leaving>> {
        self.in_repo(move |repo, host| put_away(repo, host, how.on_unsaved, how.merged_at))
    }

    fn restore(&self) -> Reply<'_, Restored> {
        self.in_repo(|repo, host| {
            if host.is_chat && !repo.exists() {
                return worktree::start_chat_over(repo, &host.tree).map(Restored::StartedOver);
            }
            worktree::restore(repo, &host.tree).map(|()| Restored::AsItWas)
        })
    }

    fn forget(&self) -> Reply<'_, ()> {
        self.in_repo(|repo, host| worktree::forget(repo, &host.tree))
    }

    fn discard(&self) -> Reply<'_, ()> {
        self.in_repo(|repo, host| worktree::discard(repo, &host.tree))
    }
}

fn push(tree: &Worktree, passage: Option<&Passage>) -> git::Result<Pushed> {
    worktree::push(tree, passage)?;
    let on_github = |remote| github_repository(&repository::remote_called(&tree.path, remote)?);
    Ok(Pushed {
        branch: tree.branch.clone(),
        origin: on_github("origin"),
        upstream: on_github("upstream"),
    })
}

fn put_away(
    repo: &Path,
    host: &Host,
    on_unsaved: OnUnsaved,
    merged_at: Option<String>,
) -> git::Result<Option<Leaving>> {
    let leaving = worktree::put_away(repo, &host.tree, on_unsaved, host.is_chat)?;
    if leaving.is_some()
        && let Some(commit) = merged_at
        && let Err(error) = worktree::drop_branch_merged_at(repo, &host.tree, &commit)
    {
        tracing::warn!("exception.message" = %error, "couldn't delete a merged branch");
    }
    Ok(leaving)
}
