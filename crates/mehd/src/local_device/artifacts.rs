use super::LocalDevice;
use crate::habitat::{ExportLimits, expand_home, read_up_to};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{
        living_artifacts::{
            CreateLivingArtifactReply, CreateLivingArtifactRequest, EditLivingArtifactReply,
            EditLivingArtifactRequest, EvalLivingArtifactOutcome, ListLivingArtifactsReply,
            WorkerEvalLivingArtifactRequest, WorkerListLivingArtifactsRequest,
            WorkerManageLivingArtifactRequest, WorkerMutateLivingArtifactStateRequest,
            WorkerReadLivingArtifactReply, WorkerReadLivingArtifactRequest,
        },
        worker_rpc,
    },
    pairing::Bytes,
};
use meh_proto::{
    id::{LivingArtifactId, ProjectId, SpaceId, ThreadId},
    living_artifact::{
        ArtifactDiagnostic, INDEX_HTML, LivingArtifactScope, LivingArtifactSummary,
        MAX_BUNDLE_BYTES, MAX_FILES_PER_VERSION, StateMutationOutcome, validate_rel_path,
    },
    thread::ThreadTarget,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

impl LocalDevice {
    pub(crate) async fn create_artifact_from_agent(
        &self,
        req: CreateLivingArtifactRequest,
    ) -> Result<CreateLivingArtifactReply, String> {
        self.ask(worker_rpc::CreateLivingArtifact {
            request: Box::new(req),
        })
        .await
        .map_err(crate::panels::extension::not_from_the_gateway)
        .map_err(error_string)
    }

    pub(crate) async fn edit_artifact_from_agent(
        &self,
        req: EditLivingArtifactRequest,
    ) -> Result<EditLivingArtifactReply, String> {
        self.ask(worker_rpc::EditLivingArtifact {
            request: Box::new(req),
        })
        .await
        .map_err(crate::panels::extension::not_from_the_gateway)
        .map_err(error_string)
    }

    pub(crate) async fn read_artifact_from_agent(
        &self,
        req: WorkerReadLivingArtifactRequest,
    ) -> Result<WorkerReadLivingArtifactReply, String> {
        self.ask(worker_rpc::ReadLivingArtifact { request: req })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    pub(crate) async fn mutate_artifact_state_from_agent(
        &self,
        req: WorkerMutateLivingArtifactStateRequest,
    ) -> Result<StateMutationOutcome, String> {
        self.ask(worker_rpc::MutateLivingArtifactState {
            request: Box::new(req),
        })
        .await
        .map_err(crate::panels::extension::not_from_the_gateway)
        .map_err(error_string)
    }

    pub(crate) async fn list_artifacts_from_agent(
        &self,
        req: WorkerListLivingArtifactsRequest,
    ) -> Result<ListLivingArtifactsReply, String> {
        let artifacts = self
            .ask(worker_rpc::ListLivingArtifacts { request: req })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)?;
        Ok(ListLivingArtifactsReply { artifacts })
    }

    pub(crate) async fn manage_artifact_from_agent(
        &self,
        req: WorkerManageLivingArtifactRequest,
    ) -> Result<LivingArtifactSummary, String> {
        self.ask(worker_rpc::ManageLivingArtifact { request: req })
            .await
            .map_err(crate::panels::extension::not_from_the_gateway)
            .map_err(error_string)
    }

    pub(crate) async fn eval_artifact_from_agent(
        &self,
        req: WorkerEvalLivingArtifactRequest,
    ) -> Result<EvalLivingArtifactOutcome, String> {
        let frame_hint = req.frame_id.clone().unwrap_or_default();
        match self
            .ask_once_tracking_uncertainty(worker_rpc::EvalLivingArtifact {
                request: Box::new(req),
            })
            .await
        {
            Ok(outcome) => Ok(outcome),
            Err((_, true)) => Ok(EvalLivingArtifactOutcome::Indeterminate {
                frame_id: frame_hint,
                reason: "lost connection to gateway while evaluation was in flight".to_owned(),
            }),
            Err((err, false)) => Err(error_string(
                crate::panels::extension::not_from_the_gateway(err),
            )),
        }
    }

    pub(crate) fn resolve_artifact_scope(
        &self,
        thread: ThreadId,
        resolved_space: Option<SpaceId>,
        scope: Option<&str>,
        scope_id: Option<&str>,
    ) -> Result<LivingArtifactScope, String> {
        let kind = scope.unwrap_or("thread");
        let target = self.worker().target(thread).map_err(error_string)?;
        match kind {
            "thread" => match scope_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => raw
                    .parse::<ThreadId>()
                    .map(LivingArtifactScope::Thread)
                    .map_err(|e| format!("invalid thread id '{raw}': {e}")),
                None => Ok(LivingArtifactScope::Thread(thread)),
            },
            "project" => match scope_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => {
                    if let Ok(id) = raw.parse::<ProjectId>() {
                        return Ok(LivingArtifactScope::Project(id));
                    }
                    let state = self.state();
                    let matches: Vec<ProjectId> = state
                        .projects
                        .iter()
                        .filter(|(_, project)| {
                            !project.is_for_chats
                                && (project.name.eq_ignore_ascii_case(raw)
                                    || project
                                        .remote
                                        .as_deref()
                                        .is_some_and(|r| r.eq_ignore_ascii_case(raw)))
                        })
                        .map(|(id, _)| *id)
                        .collect();
                    match matches.as_slice() {
                        [only] => Ok(LivingArtifactScope::Project(*only)),
                        [] => Err(format!("no project called '{raw}'")),
                        _ => Err(format!(
                            "multiple projects match '{raw}'; pass an explicit project ID"
                        )),
                    }
                }
                None => match target {
                    ThreadTarget::Project(project) => Ok(LivingArtifactScope::Project(project)),
                    _ => Err(
                        "this thread is not in a project; pass scope_id or use scope=\"thread\""
                            .to_owned(),
                    ),
                },
            },
            "space" => match scope_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => {
                    if let Ok(id) = raw.parse::<SpaceId>() {
                        return Ok(LivingArtifactScope::Space(id));
                    }
                    let state = self.state();
                    let matches: Vec<SpaceId> = state
                        .spaces
                        .iter()
                        .filter(|(_, space)| space.name.eq_ignore_ascii_case(raw))
                        .map(|(id, _)| *id)
                        .collect();
                    match matches.as_slice() {
                        [only] => Ok(LivingArtifactScope::Space(*only)),
                        [] => Err(format!("no space called '{raw}'")),
                        _ => Err(format!(
                            "multiple spaces match '{raw}'; pass an explicit space ID"
                        )),
                    }
                }
                None => resolved_space
                    .or_else(|| self.space_for(thread))
                    .map(LivingArtifactScope::Space)
                    .ok_or_else(|| {
                        "this thread is not in a space; pass scope_id or use scope=\"thread\""
                            .to_owned()
                    }),
            },
            "global" => match scope_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(_) => Err("scope_id cannot be used when scope is \"global\"".to_owned()),
                None => Ok(LivingArtifactScope::Global),
            },
            other => Err(format!(
                "unknown scope '{other}'; use thread, project, space, or global"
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
        artifact: LivingArtifactId,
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
