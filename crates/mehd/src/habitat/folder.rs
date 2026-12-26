use super::{
    ExportError, ExportLimits, ExportedFile, Habitat, OnUnsaved, Pushed, Question, Reply, Restored,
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

    fn does<T, E>(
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
    fn is_there(&self) -> bool {
        self.path.is_dir()
    }

    fn is_away(&self) -> bool {
        false
    }

    fn answers_at_once(&self) -> bool {
        self.is_there()
    }

    fn runs_in(&self) -> PathBuf {
        self.path.clone()
    }

    fn opened(&self) -> Result<PathBuf, WorkerError> {
        Ok(self.path.clone())
    }

    fn ask(&self, question: Question) -> Reply<'_, Value> {
        self.does(move |path| question.answer_in_folder(path))
    }

    fn take_out(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Reply<'_, Result<ExportedFile, ExportError>> {
        self.does(move |root| {
            let resolved = resolve_path_with_home(
                root,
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
        Box::pin(async { Ok(WorktreeStatus::NONE_UNSAVED) })
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(true) })
    }

    fn comes_back_at(&self) -> Reply<'_, String> {
        Box::pin(async { Ok(String::new()) })
    }

    fn comes_home(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn was_pushed(&self, _gateway_client: Option<GatewayClient>) -> Reply<'_, ()> {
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

    fn hears_of(&self, _branch: String) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        Box::pin(async { Err(WorkerError::Agent("that folder isn't there now".to_owned())) })
    }

    fn name_branch(&self, _title: String) -> Reply<'_, Option<String>> {
        Box::pin(async { Ok(None) })
    }

    fn copy_in(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn rests(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn put_away(&self, _on_unsaved: OnUnsaved) -> Reply<'_, Option<StagedDeletion>> {
        Box::pin(async { Ok(None) })
    }

    fn restore(&self) -> Reply<'_, Restored> {
        Box::pin(async { Ok(Restored::AsItWas) })
    }

    fn has_come_back(&self) -> Reply<'_, bool> {
        Box::pin(async { Ok(true) })
    }

    fn expire(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn discard(&self, _has_folder: bool) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}
