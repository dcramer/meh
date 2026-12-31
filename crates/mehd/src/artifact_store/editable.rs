use super::blobs::BlobStore;
use crate::space_folder::safe_files::Folder;
use meh_daemon_common::{files::ONLY_YOU, home::Home};
use meh_proto::{
    artifact::{ArtifactManifest, MAX_BUNDLE_BYTES, MAX_FILES_PER_VERSION, validate_rel_path},
    id::{ArtifactId, SpaceId, ThreadId},
};
use rustix::fs::FileType;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::DirBuilder,
    os::unix::fs::DirBuilderExt as _,
    path::PathBuf,
};

const WRITABLE_FILE: u32 = 0o600;
const MAX_BUNDLE_DEPTH: usize = 16;
const MAX_WALK_ENTRIES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditableTarget {
    pub owner: ThreadId,
    pub space: Option<SpaceId>,
    pub artifact: ArtifactId,
}

impl EditableTarget {
    fn rel_segments(&self) -> Vec<String> {
        match self.space {
            Some(space_id) => vec![
                "spaces".to_owned(),
                space_id.to_string(),
                "artifacts".to_owned(),
                self.artifact.to_string(),
            ],
            None => vec![
                "thread-artifacts".to_owned(),
                self.owner.to_string(),
                self.artifact.to_string(),
            ],
        }
    }
}

pub fn editable_dir(
    home: &Home,
    owner: ThreadId,
    space: Option<SpaceId>,
    artifact: ArtifactId,
) -> PathBuf {
    match space {
        Some(space_id) => home.space_artifact_dir(space_id, artifact),
        None => home.thread_artifact_dir(owner, artifact),
    }
}

fn open_home_root(home: &Home, create: bool) -> Result<Option<Folder>, String> {
    if create {
        DirBuilder::new()
            .recursive(true)
            .mode(ONLY_YOU)
            .create(&home.0)
            .map_err(|e| format!("couldn't prepare meh home {}: {e}", home.0.display()))?;
    }
    Folder::open(&home.0).map_err(|e| format!("couldn't open meh home safely: {e}"))
}

fn open_or_create_target(home: &Home, target: EditableTarget) -> Result<Folder, String> {
    let mut current = open_home_root(home, true)?
        .ok_or_else(|| format!("meh home missing: {}", home.0.display()))?;
    for seg in target.rel_segments() {
        current = current
            .make_folder(&seg)
            .map_err(|e| format!("unsafe or uncreatable artifact path segment {seg}: {e}"))?;
    }
    Ok(current)
}

fn open_existing_target(home: &Home, target: EditableTarget) -> Result<Option<Folder>, String> {
    let Some(mut current) = open_home_root(home, false)? else {
        return Ok(None);
    };
    for seg in target.rel_segments() {
        match current.has(&seg) {
            Ok(true) => {
                current = current
                    .folder(&seg)
                    .map_err(|e| format!("unsafe artifact path segment {seg}: {e}"))?;
            }
            Ok(false) => return Ok(None),
            Err(e) => return Err(format!("couldn't inspect artifact path segment {seg}: {e}")),
        }
    }
    Ok(Some(current))
}

pub fn materialize_bundle(
    home: &Home,
    target: EditableTarget,
    manifest: &ArtifactManifest,
    blobs: &BlobStore,
) -> Result<(), String> {
    let root = open_or_create_target(home, target)?;

    let mut wanted_files: BTreeSet<String> = BTreeSet::new();
    for (rel_path, meta) in manifest {
        let clean = validate_rel_path(rel_path)?;
        let bytes = blobs
            .get(&meta.hash)
            .map_err(|e| format!("couldn't read blob for {clean}: {e}"))?
            .ok_or_else(|| format!("missing blob for {clean}"))?;
        let parts: Vec<&str> = clean.split('/').collect();
        if parts.len() > MAX_BUNDLE_DEPTH {
            return Err(format!("artifact file path too deep: {clean}"));
        }
        let (file_name, dirs) = parts
            .split_last()
            .ok_or_else(|| format!("invalid artifact file path: {clean}"))?;
        let mut current = open_or_create_target(home, target)?;
        for seg in dirs {
            current = current
                .make_folder(seg)
                .map_err(|e| format!("couldn't create artifact subfolder {seg}: {e}"))?;
        }
        let needs_write = !current
            .is_exactly(file_name, &bytes, WRITABLE_FILE)
            .unwrap_or(false);
        if needs_write {
            current
                .replace_file(file_name, &bytes, WRITABLE_FILE)
                .map_err(|e| format!("couldn't write artifact file {clean}: {e}"))?;
        }
        wanted_files.insert(clean);
    }

    prune_extra_entries(&root, "", &wanted_files, 0)?;
    Ok(())
}

fn prune_extra_entries(
    folder: &Folder,
    prefix: &str,
    wanted_files: &BTreeSet<String>,
    depth: usize,
) -> Result<bool, String> {
    if depth > MAX_BUNDLE_DEPTH {
        return Ok(false);
    }
    let entries = folder
        .list_raw()
        .map_err(|e| format!("couldn't list artifact folder: {e}"))?;
    let mut has_kept = false;
    for (name, ftype) in entries {
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        match ftype {
            FileType::RegularFile => {
                if wanted_files.contains(&rel) {
                    has_kept = true;
                } else {
                    let _ = folder.remove(&name);
                }
            }
            FileType::Directory => {
                let prefix_slash = format!("{rel}/");
                let has_wanted_descendant = wanted_files
                    .iter()
                    .any(|wanted| wanted.starts_with(&prefix_slash));
                if !has_wanted_descendant {
                    let _ = folder.remove(&name);
                } else if let Ok(child) = folder.folder(&name) {
                    if prune_extra_entries(&child, &rel, wanted_files, depth + 1)? {
                        has_kept = true;
                    } else {
                        let _ = folder.remove(&name);
                    }
                }
            }
            _ => {
                let _ = folder.remove(&name);
            }
        }
    }
    Ok(has_kept)
}

pub fn read_editable_bundle(
    home: &Home,
    target: EditableTarget,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let root = open_existing_target(home, target)?
        .ok_or_else(|| "artifact folder is missing on disk".to_owned())?;
    let mut files = BTreeMap::new();
    let mut total_bytes = 0usize;
    let mut seen_entries = 0usize;
    walk_bundle_dir(
        &root,
        "",
        0,
        &mut seen_entries,
        &mut total_bytes,
        &mut files,
    )?;
    if files.is_empty() {
        return Err("artifact folder is empty".to_owned());
    }
    Ok(files)
}

fn walk_bundle_dir(
    folder: &Folder,
    prefix: &str,
    depth: usize,
    seen_entries: &mut usize,
    total_bytes: &mut usize,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    if depth > MAX_BUNDLE_DEPTH {
        return Err(format!(
            "artifact folder exceeds maximum nesting depth of {MAX_BUNDLE_DEPTH}"
        ));
    }
    let entries = folder
        .list_raw()
        .map_err(|e| format!("couldn't read artifact folder: {e}"))?;
    for (name, ftype) in entries {
        *seen_entries += 1;
        if *seen_entries > MAX_WALK_ENTRIES {
            return Err("artifact folder has too many entries".to_owned());
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        match ftype {
            FileType::Directory => {
                let child = folder
                    .folder(&name)
                    .map_err(|e| format!("unsafe directory {rel}: {e}"))?;
                walk_bundle_dir(&child, &rel, depth + 1, seen_entries, total_bytes, out)?;
            }
            FileType::RegularFile => {
                let clean = validate_rel_path(&rel)?;
                if out.len() >= MAX_FILES_PER_VERSION {
                    return Err(format!(
                        "artifact exceeds maximum of {MAX_FILES_PER_VERSION} files"
                    ));
                }
                let remaining = MAX_BUNDLE_BYTES.saturating_sub(*total_bytes);
                let bytes = folder
                    .read_strict_capped(&name, remaining)
                    .map_err(|e| format!("unsafe or unreadable file {clean}: {e}"))?
                    .ok_or_else(|| {
                        format!("artifact bundle exceeds maximum size of {MAX_BUNDLE_BYTES} bytes")
                    })?;
                *total_bytes = total_bytes.saturating_add(bytes.len());
                if out.insert(clean.clone(), bytes).is_some() {
                    return Err(format!("duplicate artifact file path: {clean}"));
                }
            }
            _ => {
                return Err(format!(
                    "symlinks and non-regular files are not allowed in artifact bundles: {rel}"
                ));
            }
        }
    }
    Ok(())
}

pub fn remove_editable_dir(home: &Home, target: EditableTarget) {
    let segs = target.rel_segments();
    let Some((leaf, ancestors)) = segs.split_last() else {
        return;
    };
    let Ok(Some(mut current)) = open_home_root(home, false) else {
        return;
    };
    let mut stack: Vec<(Folder, String)> = Vec::new();
    for seg in ancestors {
        let Ok(next) = current.folder(seg) else {
            return;
        };
        stack.push((current, seg.clone()));
        current = next;
    }
    let _ = current.remove(leaf);
    if current.list_raw().is_ok_and(|entries| entries.is_empty())
        && let Some((grandparent, parent_name)) = stack.pop()
    {
        let _ = grandparent.remove(&parent_name);
    }
}

pub fn relocate_editable_dir(
    home: &Home,
    old_target: EditableTarget,
    new_target: EditableTarget,
    manifest: &ArtifactManifest,
    blobs: &BlobStore,
) -> Result<(), String> {
    if old_target == new_target {
        return Ok(());
    }
    materialize_bundle(home, new_target, manifest, blobs)?;
    remove_editable_dir(home, old_target);
    Ok(())
}
