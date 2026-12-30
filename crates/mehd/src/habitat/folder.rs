use super::{
    ExportError, ExportLimits, ExportedFile, Habitat, HabitatQuery, Pushed, Reply, Restored,
    UnsavedPolicy,
    exported_file::resolve_path_with_home,
    worktree::{StagedDeletion, WorktreeStatus},
};
use crate::{
    gateway_client::GatewayClient, repository::ForAgents, store::Local, worker::WorkerError,
};
use meh_link::api::Commits;
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Folder {
    path: PathBuf,
}

impl Folder {
    pub fn new(local: &Local) -> Self {
        Self {
            path: local.worktree.path.clone(),
        }
    }

    fn run_blocking<T, E>(
        &self,
        work: impl FnOnce(&PathBuf) -> Result<T, E> + Send + 'static,
    ) -> Reply<'_, T>
    where
        T: Send + 'static,
        E: Into<WorkerError> + Send + 'static,
    {
        let path = self.path.clone();
        Box::pin(
            async move { meh_telemetry::blocking(move || work(&path).map_err(E::into)).await? },
        )
    }
}

impl Habitat for Folder {
    fn exists(&self) -> bool {
        self.path.is_dir()
    }

    fn needs_sandbox_restore(&self) -> bool {
        false
    }

    fn is_ready_for_live_queries(&self) -> bool {
        self.exists()
    }

    fn work_dir(&self) -> PathBuf {
        self.path.clone()
    }

    fn host_path(&self) -> Result<PathBuf, WorkerError> {
        Ok(self.path.clone())
    }

    fn query(&self, question: HabitatQuery) -> Reply<'_, Value> {
        self.run_blocking(move |path| question.answer_in_folder(path))
    }

    fn export_file(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>> {
        self.run_blocking(move |root| {
            let resolved =
                resolve_path_with_home(root, limits.home.as_deref(), &path, limits.allow_directory);
            let resolved = resolved.and_then(|found| {
                let is_secret = limits.files_root.as_deref().is_some_and(|files_root| {
                    meh_daemon_common::files::path_touches_secrets(files_root, &found)
                });
                match is_secret {
                    true => Err(ExportError::SecretPath),
                    false => Ok(ExportedFile::in_place(found)),
                }
            });
            Ok::<_, WorkerError>(resolved)
        })
    }

    fn worktree_status(&self) -> Reply<'_, WorktreeStatus> {
        Box::pin(async { Ok(WorktreeStatus::NONE_UNSAVED) })
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(true) })
    }

    fn thread_branch_tip_or_saved_head(&self) -> Reply<'_, String> {
        Box::pin(async { Ok(String::new()) })
    }

    fn sync_to_repo(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn sync_after_push(&self, _gateway_client: Option<GatewayClient>) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn push(&self, _gateway_client: Option<GatewayClient>) -> Reply<'_, Pushed> {
        Box::pin(async {
            Err(WorkerError::Agent(
                "this project is a folder, not a git repository".to_owned(),
            ))
        })
    }

    fn pack(&self) -> Reply<'_, Commits> {
        Box::pin(async {
            Err(WorkerError::Agent(
                "this project is a folder, not a git repository".to_owned(),
            ))
        })
    }

    fn import_branch(&self, _branch: String) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        Box::pin(async { Err(WorkerError::Agent("that folder isn't there now".to_owned())) })
    }

    fn name_branch(&self, _title: String) -> Reply<'_, Option<String>> {
        Box::pin(async { Ok(None) })
    }

    fn copy_included_files(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn close_if_idle(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn prepare_removal(&self, _policy: UnsavedPolicy) -> Reply<'_, Option<StagedDeletion>> {
        Box::pin(async { Ok(None) })
    }

    fn restore(&self) -> Reply<'_, Restored> {
        Box::pin(async { Ok(Restored::Existing) })
    }

    fn checkout_matches_expectations(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(true) })
    }

    fn expire(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn discard(&self, _has_folder: bool) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}
