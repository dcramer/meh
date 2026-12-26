use super::{
    ExportError, ExportLimits, ExportedFile, Habitat, OnUnsaved, Pushed, Question, Reply, Repos,
    Restored,
    exported_file::resolve_path_with_home,
    worktree::{self, StagedDeletion, Worktree, WorktreeStatus},
};
use crate::{
    gateway_client::GatewayClient,
    git,
    git_proxy::GitProxy,
    repository::{
        self, ForAgents, Toward, agent_worktree_include_files, for_agents, worktree_include_files,
    },
    search_path,
    store::Local,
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

    fn answers_at_once(&self) -> bool {
        self.is_there()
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

    fn take_out(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>> {
        self.does(move |host| {
            let resolved = resolve_path_with_home(
                &host.tree.path,
                limits.home.as_deref(),
                &path,
                limits.allow_directory,
            );
            let resolved = resolved.and_then(|found| {
                let is_secret = limits
                    .files_root
                    .as_deref()
                    .is_some_and(|files_root| crate::files::path_touches_secrets(files_root, &found));
                match is_secret {
                    true => Err(ExportError::IsASecret),
                    false => Ok(ExportedFile::in_place(found)),
                }
            });
            Ok::<_, WorkerError>(resolved)
        })
    }

    fn look(&self) -> Reply<'_, WorktreeStatus> {
        self.in_repo(|repo, host| worktree::inspect(repo, &host.tree))
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        self.in_repo(|repo, host| worktree::has_nothing_saved(repo, &host.tree))
    }

    fn comes_back_at(&self) -> Reply<'_, String> {
        self.in_repo(|repo, host| worktree::current_or_saved_head(repo, &host.tree))
    }

    fn comes_home(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn was_pushed(&self, _gateway_client: Option<GatewayClient>) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed> {
        Box::pin(async move {
            let git_proxy = match gateway_client {
                Some(gateway_client) => {
                    GitProxy::start(gateway_client, &self.tree.path, Toward::Pushing).await
                }
                None => None,
            };
            search_path::now().await;
            self.does(move |host| push(&host.tree, git_proxy.as_ref()))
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
            let at = worktree::current_or_saved_head(repo, &host.tree)?;
            let copied = agent_worktree_include_files(repo, &host.tree.base)?;
            for_agents(repo.to_owned(), &at, &copied)
        })
    }

    fn name_branch(&self, title: String) -> Reply<'_, Option<String>> {
        self.in_repo(move |repo, host| worktree::name_branch(repo, &host.tree, &title))
    }

    fn copy_in(&self) -> Reply<'_, ()> {
        self.in_repo(|repo, host| {
            let files = worktree_include_files(repo, &host.tree.base)?;
            let copied = repository::copy(repo, &host.tree.path, &files);
            copied.map_err(|error| {
                WorkerError::Agent(format!("couldn't copy the project's files: {error}"))
            })
        })
    }

    fn rests(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn put_away(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>> {
        self.in_repo(move |repo, host| {
            worktree::prepare_removal(repo, &host.tree, on_unsaved, host.is_chat)
        })
    }

    fn restore(&self) -> Reply<'_, Restored> {
        self.in_repo(|repo, host| {
            if host.is_chat && !repo.exists() {
                return worktree::start_chat_over(repo, &host.tree).map(Restored::StartedOver);
            }
            worktree::restore(repo, &host.tree).map(|()| Restored::AsItWas)
        })
    }

    fn has_come_back(&self) -> Reply<'_, bool> {
        self.in_repo(|repo, host| worktree::has_expected_branch(repo, &host.tree))
    }

    fn expire(&self) -> Reply<'_, ()> {
        self.in_repo(|repo, host| worktree::delete_saved_refs(repo, &host.tree))
    }

    fn discard(&self, has_folder: bool) -> Reply<'_, ()> {
        self.in_repo(move |repo, host| worktree::discard(repo, &host.tree, has_folder))
    }
}

fn push(tree: &Worktree, git_proxy: Option<&GitProxy>) -> git::Result<Pushed> {
    worktree::push(tree, git_proxy)?;
    let on_github = |remote| github_repository(&repository::remote_called(&tree.path, remote)?);
    Ok(Pushed {
        branch: tree.branch.clone(),
        origin: on_github("origin"),
        upstream: on_github("upstream"),
    })
}
