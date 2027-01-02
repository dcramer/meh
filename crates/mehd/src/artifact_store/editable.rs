use super::blobs::BlobStore;
use crate::space_folder::{
    SpaceFolderError,
    safe_files::{Folder, is_unfinished},
};
use meh_daemon_common::{files::ONLY_YOU, formatting::error_string, home::Home};
use meh_proto::{
    artifact::{
        ArtifactManifest, MAX_BUNDLE_BYTES, MAX_FILES_PER_VERSION, is_private_file,
        validate_rel_path,
    },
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
    pub fn is_same_folder(&self, other: &Self) -> bool {
        self.rel_segments() == other.rel_segments()
    }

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
    for rel_path in manifest.keys() {
        wanted_files.insert(validate_rel_path(rel_path)?);
    }
    prune_extra_entries(&root, "", &wanted_files, 0)?;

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
    }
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
    let not_removed = |e| format!("couldn't clear the artifact folder: {e}");
    let mut has_kept = false;
    for (name, ftype) in entries {
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if is_private_file(&rel) && !is_unfinished(&name) && !is_or_holds(wanted_files.iter(), &rel)
        {
            has_kept = true;
            continue;
        }
        match ftype {
            FileType::RegularFile => {
                if wanted_files.contains(&rel) {
                    has_kept = true;
                } else {
                    folder.remove(&name).map_err(not_removed)?;
                }
            }
            FileType::Directory => {
                if let Ok(child) = folder.folder(&name) {
                    if prune_extra_entries(&child, &rel, wanted_files, depth + 1)? {
                        has_kept = true;
                    } else {
                        folder.remove(&name).map_err(not_removed)?;
                    }
                }
            }
            _ => {
                folder.remove(&name).map_err(not_removed)?;
            }
        }
    }
    Ok(has_kept)
}

pub fn read_editable_bundle(
    home: &Home,
    target: EditableTarget,
    saved: &ArtifactManifest,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    read_existing_bundle(home, target, saved)?
        .ok_or_else(|| "artifact folder is missing or empty".to_owned())
}

pub fn read_existing_bundle(
    home: &Home,
    target: EditableTarget,
    saved: &ArtifactManifest,
) -> Result<Option<BTreeMap<String, Vec<u8>>>, String> {
    let Some(root) = open_existing_target(home, target)? else {
        return Ok(None);
    };
    let mut files = BTreeMap::new();
    let mut total_bytes = 0usize;
    let mut seen_entries = 0usize;
    walk_bundle_dir(
        &root,
        "",
        0,
        saved,
        &mut seen_entries,
        &mut total_bytes,
        &mut files,
    )?;
    Ok((!files.is_empty()).then_some(files))
}

fn is_or_holds<'a>(mut files: impl Iterator<Item = &'a String>, rel: &str) -> bool {
    files.any(|path| {
        path.strip_prefix(rel)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn walk_bundle_dir(
    folder: &Folder,
    prefix: &str,
    depth: usize,
    saved: &ArtifactManifest,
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
        if is_unfinished(&name) {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if is_private_file(&rel) && !is_or_holds(saved.keys(), &rel) {
            continue;
        }
        *seen_entries += 1;
        if *seen_entries > MAX_WALK_ENTRIES {
            return Err("artifact folder has too many entries".to_owned());
        }
        match ftype {
            FileType::Directory => {
                let child = folder
                    .folder(&name)
                    .map_err(|e| format!("unsafe directory {rel}: {e}"))?;
                walk_bundle_dir(
                    &child,
                    &rel,
                    depth + 1,
                    saved,
                    seen_entries,
                    total_bytes,
                    out,
                )?;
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

fn open_parent(
    home: &Home,
    target: EditableTarget,
) -> Result<Option<(Folder, String)>, SpaceFolderError> {
    let mut segs = target.rel_segments();
    let leaf = segs.pop().unwrap_or_default();
    let Some(mut current) = Folder::open(&home.0)? else {
        return Ok(None);
    };
    for seg in &segs {
        if !current.has(seg)? {
            return Ok(None);
        }
        current = current.folder(seg)?;
    }
    Ok(Some((current, leaf)))
}

pub fn remove_editable_dir(home: &Home, target: EditableTarget) -> Result<(), SpaceFolderError> {
    let Some((parent, leaf)) = open_parent(home, target)? else {
        return Ok(());
    };
    parent.remove(&leaf)?;
    remove_empty_parent(home, target);
    Ok(())
}

pub fn move_editable_dir(
    home: &Home,
    from: EditableTarget,
    to: EditableTarget,
) -> Result<bool, String> {
    let has_folder = |target| open_existing_target(home, target).map(|its| its.is_some());
    if !has_folder(from)? {
        return has_folder(to);
    }
    let (old_parent, old_name) = open_parent(home, from)
        .map_err(error_string)?
        .ok_or("the folder is gone")?;
    open_or_create_target(home, to)?;
    let (new_parent, new_name) = open_parent(home, to)
        .map_err(error_string)?
        .ok_or("the new folder is gone")?;
    new_parent.remove(&new_name).map_err(error_string)?;
    old_parent
        .move_folder(&old_name, &new_parent, &new_name)
        .map_err(error_string)?;
    remove_empty_parent(home, from);
    Ok(true)
}

fn remove_empty_parent(home: &Home, target: EditableTarget) {
    let folder = editable_dir(home, target.owner, target.space, target.artifact);
    if let Some(parent) = folder.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}
