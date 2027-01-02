use super::LocalDevice;
use crate::{
    artifact_store::WorkerArtifactStore,
    habitat::{ExportLimits, expand_home, read_up_to},
    now_ms,
};
use meh_daemon_common::{formatting::error_string, log_error};
use meh_link::{
    api::{
        Report,
        artifacts::{
            ArtifactBlobSelection, ArtifactLocation, ArtifactReport, CreateArtifactReply,
            CreateArtifactRequest, EditArtifactReply, EditArtifactRequest, EvalArtifactOutcome,
            ListArtifactVersionsReply, ListArtifactsReply, ManageArtifactAction,
            MoveArtifactTarget, WorkerArtifactData, WorkerArtifactEdited, WorkerArtifactManaged,
            WorkerArtifactStateMutated, WorkerEvalArtifactRequest, WorkerListArtifactsRequest,
            WorkerManageArtifactRequest, WorkerMutateArtifactStateRequest, WorkerReadArtifactReply,
            WorkerReadArtifactRequest,
        },
        worker_rpc,
    },
    pairing::Bytes,
    rpc::RpcError,
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactSummary, INDEX_HTML, MAX_BUNDLE_BYTES, MAX_FILES_PER_VERSION,
        StateMutation, StateMutationOutcome, is_private_file, validate_rel_path,
    },
    id::{ArtifactId, MessageId, ThreadId},
    thread::ThreadTarget,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

const ARTIFACTS_AT_ONCE: usize = 200;

impl LocalDevice {
    fn report_artifacts(&self, reports: impl IntoIterator<Item = ArtifactReport>) {
        for report in reports {
            self.report(Report::Artifact {
                changed: Box::new(report),
            });
        }
    }

    pub(super) fn all_artifacts(&self) -> Result<Vec<Report>, RpcError> {
        let ids = self.0.artifacts.ids()?;
        let mut all = self.0.artifacts.summaries(&ids).into_iter().peekable();
        let mut reports = vec![];
        while all.peek().is_some() {
            reports.push(Report::Artifacts {
                artifacts: all.by_ref().take(ARTIFACTS_AT_ONCE).collect(),
                ids: None,
            });
        }
        reports.push(Report::Artifacts {
            artifacts: vec![],
            ids: Some(ids),
        });
        Ok(reports)
    }

    pub(crate) fn editable_artifact_path_for(
        &self,
        thread: ThreadId,
        artifact: ArtifactId,
    ) -> Option<String> {
        if self.worker().is_sandboxed(thread).unwrap_or(true) {
            return None;
        }
        let dir = self.0.artifacts.editable_dir_for(artifact, thread)?;
        Some(dir.display().to_string())
    }

    pub(super) async fn worker_create_artifact(
        &self,
        artifact: ArtifactId,
        location: ArtifactLocation,
        is_sandboxed: bool,
        request: CreateArtifactRequest,
    ) -> Result<CreateArtifactReply, RpcError> {
        let _in_order = self.0.artifact_orders.lock().await;
        let store = self.0.artifacts.clone();
        meh_telemetry::blocking(move || {
            store.create(artifact, location, is_sandboxed, &request, now_ms())
        })
        .await
        .map_err(|e| RpcError::from(error_string(e)))?
    }

    pub(super) async fn worker_edit_artifact(
        &self,
        caller_sandboxed: bool,
        request: EditArtifactRequest,
    ) -> Result<WorkerArtifactEdited, RpcError> {
        let artifact = request.artifact;
        let from_folder = request.from_folder;
        self.with_artifact_folder(move |store| match from_folder {
            true => store.finish_folder(artifact, now_ms()),
            false => store.save_folder(artifact, now_ms()),
        })
        .await?;
        let store = self.0.artifacts.clone();
        let (reply, report) =
            meh_telemetry::blocking(move || store.edit(caller_sandboxed, &request, now_ms()))
                .await
                .map_err(|e| RpcError::from(error_string(e)))??;
        self.report_artifacts(report);
        Ok(reply)
    }

    async fn with_artifact_folder(
        &self,
        saves: impl FnOnce(&WorkerArtifactStore) -> Result<Option<ArtifactReport>, RpcError>
        + Send
        + 'static,
    ) -> Result<(), RpcError> {
        let store = self.0.artifacts.clone();
        let report = meh_telemetry::blocking(move || saves(&store))
            .await
            .map_err(|e| RpcError::from(error_string(e)))??;
        self.report_artifacts(report);
        Ok(())
    }

    pub(super) async fn worker_read_artifact(
        &self,
        artifact: ArtifactId,
        version: Option<u64>,
        known_state_rev: Option<u64>,
        include_state: bool,
        include_checkpoint: bool,
        blobs: ArtifactBlobSelection,
    ) -> Result<WorkerArtifactData, RpcError> {
        let store = self.0.artifacts.clone();
        meh_telemetry::blocking(move || {
            store.read(
                artifact,
                version,
                known_state_rev,
                include_state,
                include_checkpoint,
                &blobs,
            )
        })
        .await
        .map_err(|e| RpcError::from(error_string(e)))?
    }

    pub(super) async fn worker_list_artifact_versions(
        &self,
        artifact: ArtifactId,
    ) -> Result<ListArtifactVersionsReply, RpcError> {
        let store = self.0.artifacts.clone();
        meh_telemetry::blocking(move || store.list_versions(artifact))
            .await
            .map_err(|e| RpcError::from(error_string(e)))?
    }

    pub(super) async fn worker_mutate_artifact_state(
        &self,
        artifact: ArtifactId,
        mutation: StateMutation,
        caller_thread: Option<ThreadId>,
        caller_sandboxed: bool,
    ) -> Result<WorkerArtifactStateMutated, RpcError> {
        let store = self.0.artifacts.clone();
        let (reply, report) = meh_telemetry::blocking(move || {
            store.mutate_state(
                artifact,
                &mutation,
                caller_thread,
                caller_sandboxed,
                now_ms(),
            )
        })
        .await
        .map_err(|e| RpcError::from(error_string(e)))??;
        self.report_artifacts(report);
        Ok(reply)
    }

    pub(super) async fn worker_manage_artifact(
        &self,
        artifact: ArtifactId,
        action: ManageArtifactAction,
        actor_thread: Option<ThreadId>,
        actor_sandboxed: bool,
        move_target: Option<MoveArtifactTarget>,
    ) -> Result<WorkerArtifactManaged, RpcError> {
        let saves = move |store: &WorkerArtifactStore| store.save_folder(artifact, now_ms());
        match &action {
            ManageArtifactAction::RestoreVersion { .. }
            | ManageArtifactAction::RestoreCheckpoint { .. } => {
                self.with_artifact_folder(saves).await?;
            }
            ManageArtifactAction::Move { .. } | ManageArtifactAction::Archive => {
                let saved = self.with_artifact_folder(saves).await;
                log_error("couldn't save an artifact's folder", saved);
            }
            ManageArtifactAction::RestoreArchived | ManageArtifactAction::Rename { .. } => {}
        }
        let store = self.0.artifacts.clone();
        let (reply, report) = meh_telemetry::blocking(move || {
            store.manage(
                artifact,
                &action,
                actor_thread,
                actor_sandboxed,
                move_target,
                now_ms(),
            )
        })
        .await
        .map_err(|e| RpcError::from(error_string(e)))??;
        self.report_artifacts(report);
        Ok(reply)
    }

    pub(super) async fn worker_delete_artifact(
        &self,
        artifact: ArtifactId,
    ) -> Result<(), RpcError> {
        let _in_order = self.0.artifact_orders.lock().await;
        let store = self.0.artifacts.clone();
        meh_telemetry::blocking(move || store.delete(artifact))
            .await
            .map_err(|e| RpcError::from(error_string(e)))?
    }

    pub(super) async fn sync_thread_artifacts_on_turn_end(
        &self,
        thread: ThreadId,
        _target: ThreadTarget,
    ) {
        if self.worker().is_sandboxed(thread).unwrap_or(true) {
            return;
        }
        let store = self.0.artifacts.clone();
        let reports =
            meh_telemetry::blocking(move || store.sync_editable_for_owner(thread, now_ms()))
                .await
                .unwrap_or_default();
        self.report_artifacts(reports);
    }

    pub(super) fn thread_and_those_above(&self, thread: ThreadId) -> Vec<ThreadId> {
        let mut line = vec![thread];
        while line.len() < meh_link::api::artifacts::MAX_ROOT_DEPTH
            && let Some(last) = line.last()
            && let Some(parent) = self.worker().summary(*last).ok().and_then(|its| its.parent)
            && !line.contains(&parent)
        {
            line.push(parent);
        }
        line
    }

    pub(super) async fn gc_artifact_blobs(&self) -> Result<(), crate::worker::WorkerError> {
        let store = self.0.artifacts.clone();
        let _ = meh_telemetry::blocking(move || store.gc_blobs())
            .await
            .map_err(|e| crate::worker::WorkerError::Io(std::io::Error::other(e.to_string())))?
            .map_err(|e| crate::worker::WorkerError::Io(std::io::Error::other(e)))?;
        Ok(())
    }

    pub(crate) async fn create_artifact_from_agent(
        &self,
        mut req: CreateArtifactRequest,
    ) -> Result<CreateArtifactReply, String> {
        req.idempotency_key
            .get_or_insert_with(|| MessageId::made_at(now_ms()).to_string());
        self.ask_with_retry(worker_rpc::CreateArtifact {
            request: Box::new(req),
        })
        .await
        .map_err(crate::panels::extension::not_from_the_gateway)
        .map_err(error_string)
    }

    pub(crate) async fn edit_artifact_from_agent(
        &self,
        req: EditArtifactRequest,
    ) -> Result<EditArtifactReply, String> {
        self.ask(worker_rpc::EditArtifact {
            request: Box::new(req),
        })
        .await
        .map_err(crate::panels::extension::not_from_the_gateway)
        .map_err(error_string)
    }

    pub(crate) async fn read_artifact_from_agent(
        &self,
        req: WorkerReadArtifactRequest,
    ) -> Result<WorkerReadArtifactReply, String> {
        self.ask(worker_rpc::ReadArtifact { request: req })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    pub(crate) async fn mutate_artifact_state_from_agent(
        &self,
        req: WorkerMutateArtifactStateRequest,
    ) -> Result<StateMutationOutcome, String> {
        self.ask(worker_rpc::MutateArtifactState {
            request: Box::new(req),
        })
        .await
        .map_err(crate::panels::extension::not_from_the_gateway)
        .map_err(error_string)
    }

    pub(crate) async fn list_artifacts_from_agent(
        &self,
        req: WorkerListArtifactsRequest,
    ) -> Result<ListArtifactsReply, String> {
        let artifacts = self
            .ask(worker_rpc::ListArtifacts { request: req })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)?;
        Ok(ListArtifactsReply { artifacts })
    }

    pub(crate) async fn manage_artifact_from_agent(
        &self,
        req: WorkerManageArtifactRequest,
    ) -> Result<ArtifactSummary, String> {
        self.ask(worker_rpc::ManageArtifact { request: req })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    pub(crate) async fn eval_artifact_from_agent(
        &self,
        req: WorkerEvalArtifactRequest,
    ) -> Result<EvalArtifactOutcome, String> {
        let frame_hint = req.frame_id.clone().unwrap_or_default();
        match self
            .ask_once_tracking_uncertainty(worker_rpc::EvalArtifact {
                request: Box::new(req),
            })
            .await
        {
            Ok(outcome) => Ok(outcome),
            Err((_, true)) => Ok(EvalArtifactOutcome::Indeterminate {
                frame_id: frame_hint,
                reason: "lost connection to gateway while evaluation was in flight".to_owned(),
            }),
            Err((err, false)) => Err(error_string(
                crate::panels::extension::not_from_the_gateway(err),
            )),
        }
    }

    pub(crate) async fn snapshot_artifact_source(
        &self,
        thread: ThreadId,
        source_path: &str,
    ) -> Result<BTreeMap<String, Bytes>, String> {
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        let workspace_root = habitat.work_dir();
        let user_home = self.0.user.clone();
        let limits = ExportLimits {
            allow_directory: true,
            ..ExportLimits::file(MAX_BUNDLE_BYTES as u64)
        };
        let exported = self
            .export_file(thread, source_path, limits)
            .await?
            .map_err(|why| why.describe(source_path))?;
        let is_copy = exported.is_copy();
        let raw_given = source_path.to_owned();
        meh_telemetry::blocking(move || {
            if !is_copy {
                reject_symlink_chain(&workspace_root, &user_home, &raw_given)?;
            }
            snapshot_exported_path(exported.path())
        })
        .await
        .map_err(error_string)?
    }

    pub(crate) async fn surface_artifact_diagnostic(
        &self,
        thread: ThreadId,
        artifact: ArtifactId,
        name: &str,
        version: u64,
        diagnostic: &ArtifactDiagnostic,
    ) -> Result<(), String> {
        let location = match (&diagnostic.source, diagnostic.line) {
            (Some(src), Some(line)) => format!(" ({src}:{line})"),
            (Some(src), None) => format!(" ({src})"),
            _ => String::new(),
        };
        let text = format!(
            "Artifact \"{name}\" (id {artifact}, v{version}) runtime error{location}: {}",
            diagnostic.message
        );
        self.worker()
            .set_context(
                thread,
                format!("artifact:{artifact}"),
                format!("Artifact \"{name}\""),
                text,
            )
            .await
            .map_err(error_string)
    }
}

fn reject_symlink_chain(root: &Path, home: &Path, given: &str) -> Result<(), String> {
    let expanded = expand_home(Some(home), given);
    let candidate = if expanded.is_absolute() {
        expanded
    } else {
        root.join(expanded)
    };
    let meta = fs::symlink_metadata(&candidate)
        .map_err(|_| format!("there's no file or folder {given}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "symlinks are not allowed in artifact bundles: {given}"
        ));
    }
    let mut cur = PathBuf::new();
    for component in candidate.components() {
        match component {
            Component::Prefix(prefix) => cur.push(prefix.as_os_str()),
            Component::RootDir => cur.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                cur.push("..");
            }
            Component::Normal(part) => {
                cur.push(part);
                if let Ok(m) = fs::symlink_metadata(&cur)
                    && m.file_type().is_symlink()
                    && cur.starts_with(root)
                {
                    return Err(format!(
                        "symlinks are not allowed in artifact bundles: {}",
                        cur.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

fn snapshot_exported_path(root: &Path) -> Result<BTreeMap<String, Bytes>, String> {
    let meta = fs::symlink_metadata(root).map_err(|e| format!("couldn't read source: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("symlinks are not allowed in artifact bundles".to_owned());
    }
    if meta.is_file() {
        let bytes = read_up_to(MAX_BUNDLE_BYTES as u64, root)
            .map_err(|why| why.describe(&root.display().to_string()))?;
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "invalid artifact filename".to_owned())?;
        let lower = name.to_ascii_lowercase();
        let key = if lower.ends_with(".html") || lower.ends_with(".htm") {
            INDEX_HTML.to_owned()
        } else {
            validate_rel_path(name)?
        };
        return Ok(BTreeMap::from([(key, Bytes(bytes))]));
    }
    if !meta.is_dir() {
        return Err("source_path must be a plain file or directory".to_owned());
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|e| format!("couldn't resolve source directory: {e}"))?;
    let mut files = BTreeMap::new();
    let mut total_bytes = 0usize;
    let mut stack: Vec<(PathBuf, String)> = vec![(canonical_root.clone(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let mut entries: Vec<fs::DirEntry> = fs::read_dir(&dir)
            .map_err(|e| format!("couldn't read directory {}: {e}", dir.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("couldn't read directory entry: {e}"))?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let file_type = entry
                .file_type()
                .map_err(|e| format!("couldn't inspect entry: {e}"))?;
            let raw_name = entry
                .file_name()
                .into_string()
                .map_err(|_| "artifact file names must be valid UTF-8".to_owned())?;
            let rel = if prefix.is_empty() {
                raw_name
            } else {
                format!("{prefix}/{raw_name}")
            };
            if is_private_file(&rel) {
                continue;
            }
            if file_type.is_symlink() {
                return Err(format!(
                    "symlinks are not allowed in artifact bundles: {rel}"
                ));
            }
            let path = entry.path();
            let canonical = path
                .canonicalize()
                .map_err(|e| format!("couldn't resolve {rel}: {e}"))?;
            if !canonical.starts_with(&canonical_root) {
                return Err(format!("path escapes artifact source directory: {rel}"));
            }
            if file_type.is_dir() {
                stack.push((canonical, rel));
            } else if file_type.is_file() {
                let clean = validate_rel_path(&rel)?;
                if files.len() >= MAX_FILES_PER_VERSION {
                    return Err(format!(
                        "artifact bundle exceeds maximum of {MAX_FILES_PER_VERSION} files"
                    ));
                }
                let remaining = MAX_BUNDLE_BYTES.saturating_sub(total_bytes) as u64;
                let bytes =
                    read_up_to(remaining, &canonical).map_err(|why| why.describe(&clean))?;
                total_bytes = total_bytes.saturating_add(bytes.len());
                if files.insert(clean.clone(), Bytes(bytes)).is_some() {
                    return Err(format!("duplicate artifact file path: {clean}"));
                }
            } else {
                return Err(format!(
                    "unsupported non-file entry in artifact bundle: {rel}"
                ));
            }
        }
    }
    if files.is_empty() {
        return Err("source_path directory is empty".to_owned());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::TestDir;

    #[test]
    fn snapshot_reads_nested_bundle_and_maps_single_html_to_index() {
        let dir = TestDir::new();
        let single = dir.join("dashboard.html");
        fs::write(&single, "<h1>Hi</h1>").unwrap();
        let one = snapshot_exported_path(&single).unwrap();
        assert_eq!(one.keys().collect::<Vec<_>>(), vec!["index.html"]);
        assert_eq!(one["index.html"].0, b"<h1>Hi</h1>");

        let bundle = dir.join("widget");
        fs::create_dir_all(bundle.join("lib")).unwrap();
        fs::write(
            bundle.join("index.html"),
            "<script type=\"module\" src=\"./lib/app.js\"></script>",
        )
        .unwrap();
        fs::write(bundle.join("lib/app.js"), "export const x = 1;").unwrap();
        let all = snapshot_exported_path(&bundle).unwrap();
        assert_eq!(
            all.keys().collect::<Vec<_>>(),
            vec!["index.html", "lib/app.js"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_rejects_symlinks_inside_bundle() {
        let dir = TestDir::new();
        let secret = dir.join("secret.txt");
        fs::write(&secret, "top-secret").unwrap();
        let bundle = dir.join("widget");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("index.html"), "<h1>ok</h1>").unwrap();
        std::os::unix::fs::symlink(&secret, bundle.join("leak.txt")).unwrap();
        let err = snapshot_exported_path(&bundle).unwrap_err();
        assert!(err.contains("symlinks are not allowed"), "{err}");

        let root_link = dir.join("link-widget");
        std::os::unix::fs::symlink(&bundle, &root_link).unwrap();
        let root_err = snapshot_exported_path(&root_link).unwrap_err();
        assert!(root_err.contains("symlinks are not allowed"), "{root_err}");
    }

    #[test]
    fn snapshot_leaves_out_hidden_files_and_source_maps() {
        let dir = TestDir::new();
        let bundle = dir.join("app");
        fs::create_dir_all(bundle.join(".git")).unwrap();
        fs::create_dir_all(bundle.join("lib")).unwrap();
        for path in [
            "index.html",
            "lib/app.js",
            ".env",
            " .env.local",
            ".git/config",
            "lib/.secret.json",
            "lib/app.js.map",
        ] {
            fs::write(bundle.join(path), "x").unwrap();
        }
        let files = snapshot_exported_path(&bundle).unwrap();
        assert_eq!(
            files.keys().collect::<Vec<_>>(),
            vec!["index.html", "lib/app.js"]
        );
    }

    #[test]
    fn snapshot_enforces_file_count_limit() {
        let dir = TestDir::new();
        let bundle = dir.join("many");
        fs::create_dir_all(&bundle).unwrap();
        for i in 0..=MAX_FILES_PER_VERSION {
            fs::write(bundle.join(format!("f{i}.txt")), "x").unwrap();
        }
        let err = snapshot_exported_path(&bundle).unwrap_err();
        assert!(err.contains("maximum"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_rejects_duplicate_trimmed_paths() {
        let dir = TestDir::new();
        let bundle = dir.join("dup");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("index.html"), "<h1>a</h1>").unwrap();
        fs::write(bundle.join("index.html "), "<h1>b</h1>").unwrap();
        let err = snapshot_exported_path(&bundle).unwrap_err();
        assert!(err.contains("duplicate artifact file path"), "{err}");
    }
}
