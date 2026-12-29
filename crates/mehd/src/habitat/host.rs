use super::{
    ExportError, ExportLimits, ExportedFile, Habitat, OnUnsaved, Pushed, Question, Reply, Repos,
    Restored,
    exported_file::resolve_path_with_home,
    worktree::{self, StagedDeletion, Worktree, WorktreeStatus},
};
use crate::{
    gateway_client::GatewayClient,
    git,
    git_proxy::{GitProxy, ProxyUse},
    remote_git::PushedWith,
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
    fn exists(&self) -> bool {
        self.tree.path.is_dir()
    }

    fn needs_sandbox_restore(&self) -> bool {
        false
    }

    fn is_ready_for_live_queries(&self) -> bool {
        self.exists()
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

    fn export_file(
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
                let is_secret = limits.files_root.as_deref().is_some_and(|files_root| {
                    meh_daemon_common::files::path_touches_secrets(files_root, &found)
                });
                match is_secret {
                    true => Err(ExportError::IsASecret),
                    false => Ok(ExportedFile::in_place(found)),
                }
            });
            Ok::<_, WorkerError>(resolved)
        })
    }

    fn worktree_status(&self) -> Reply<'_, WorktreeStatus> {
        self.in_repo(|repo, host| worktree::inspect(repo, &host.tree))
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        self.in_repo(|repo, host| worktree::has_nothing_saved(repo, &host.tree))
    }

    fn thread_branch_tip_or_saved_head(&self) -> Reply<'_, String> {
        self.in_repo(|repo, host| worktree::thread_branch_tip_or_saved_head(repo, &host.tree))
    }

    fn sync_to_repo(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn sync_after_push(&self, _gateway_client: Option<GatewayClient>) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn push(&self, gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed> {
        Box::pin(async move {
            let git_proxy = match gateway_client {
                Some(gateway_client) => {
                    GitProxy::start(
                        gateway_client,
                        &self.tree.path,
                        Toward::Pushing,
                        ProxyUse::IfTheComputersGitCant,
                    )
                    .await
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

    fn import_branch(&self, _branch: String) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        self.in_repo(|repo, host| {
            if host.is_chat && !repo.exists() {
                return Ok(ForAgents::default());
            }
            let at = worktree::thread_branch_tip_or_saved_head(repo, &host.tree)?;
            let copied = agent_worktree_include_files(repo, &host.tree.base)?;
            for_agents(repo.to_owned(), &at, &copied)
        })
    }

    fn name_branch(&self, title: String) -> Reply<'_, Option<String>> {
        self.in_repo(move |repo, host| worktree::name_branch(repo, &host.tree, &title))
    }

    fn copy_included_files(&self) -> Reply<'_, ()> {
        self.in_repo(|repo, host| {
            let files = worktree_include_files(repo, &host.tree.base)?;
            let copied = repository::copy(repo, &host.tree.path, &files);
            copied.map_err(|error| {
                WorkerError::Agent(format!("couldn't copy the project's files: {error}"))
            })
        })
    }

    fn close_if_idle(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn prepare_removal(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>> {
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

    fn checkout_matches_expectations(&self) -> Reply<'_, bool> {
        self.in_repo(|repo, host| worktree::checkout_matches_expectations(repo, &host.tree))
    }

    fn expire(&self) -> Reply<'_, ()> {
        self.in_repo(|repo, host| worktree::delete_saved_refs(repo, &host.tree))
    }

    fn discard(&self, has_folder: bool) -> Reply<'_, ()> {
        self.in_repo(move |repo, host| worktree::discard(repo, &host.tree, has_folder))
    }
}

fn push(tree: &Worktree, git_proxy: Option<&GitProxy>) -> git::Result<Pushed> {
    let with = worktree::push(tree, git_proxy)?;
    let on_github = |remote| github_repository(&repository::remote_called(&tree.path, remote)?);
    let new_at = match with {
        PushedWith::TheComputersGit { new_at } => new_at,
        PushedWith::SignIn => Vec::new(),
    };
    let new_at = new_at.iter().filter_map(|to| github_repository(to));
    Ok(Pushed {
        without_the_gateway: new_at.collect(),
        branch: tree.branch.clone(),
        origin: on_github("origin"),
        upstream: on_github("upstream"),
    })
}
