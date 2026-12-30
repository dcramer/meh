use super::{
    guest_git::parts::{DEEPEST, Entry, Kind, Listing, MOST_ENTRIES, Mark, PART},
    instance::{Outcome, Sandbox},
    requests::SandboxAction,
};
use crate::{
    habitat::exported_file::{ExportError, ExportLimits, ExportedFile, expand_home, is_procfs},
    runner::NoAnswer,
    worker::WorkerError,
};
use meh_daemon_common::{
    disk_reserve::{check_room, describe_write_error},
    files::{lexical_is_under, path_touches_secrets},
    temp_dir::TempDir,
};
use meh_link::pairing::Bytes;
use std::{
    collections::HashSet,
    fs::{DirBuilder, File, OpenOptions},
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::{Component, Path, PathBuf},
};

const ONLY_YOU: u32 = 0o600;
const ONLY_YOU_EXECUTE: u32 = 0o700;

pub enum Stops {
    Refused(ExportError),
    Failed(WorkerError),
}

impl From<ExportError> for Stops {
    fn from(why: ExportError) -> Self {
        Self::Refused(why)
    }
}

impl From<WorkerError> for Stops {
    fn from(error: WorkerError) -> Self {
        Self::Failed(error)
    }
}

impl From<io::Error> for Stops {
    fn from(error: io::Error) -> Self {
        Self::Failed(WorkerError::Agent(describe_write_error(&error)))
    }
}

async fn blocking<T: Send + 'static>(
    does: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, Stops> {
    let done = meh_telemetry::blocking(does).await;
    Ok(done.map_err(WorkerError::from)??)
}

fn checked(listing: &Listing, limits: &ExportLimits) -> Result<u64, ExportError> {
    let Listing { entries, .. } = listing;
    let is_one = matches!(
        entries.as_slice(),
        [Entry {
            kind: Kind::File { .. },
            ..
        }]
    );
    if entries.is_empty() || !(is_one || limits.allow_directory) {
        return Err(ExportError::IsNoFile);
    }
    if entries.len() > MOST_ENTRIES {
        return Err(ExportError::HasTooMany);
    }
    let mut seen = HashSet::new();
    let (mut bytes, most) = (0_u64, limits.max_bytes);
    for Entry { name, kind } in entries {
        let parts: Vec<_> = Path::new(name).components().collect();
        let is_plain = |part: &Component| matches!(part, Component::Normal(_));
        let is_within = !parts.is_empty() && parts.iter().all(is_plain);
        if !is_within || !seen.insert(name.to_lowercase()) {
            return Err(ExportError::Holds { name: name.clone() });
        }
        if parts.len() > DEEPEST + 1 {
            return Err(ExportError::HasTooMany);
        }
        if let Kind::File { mark, .. } = kind {
            bytes = bytes.saturating_add(mark.bytes);
        }
    }
    match bytes > most {
        true => Err(ExportError::IsTooBig { bytes, most }),
        false => Ok(bytes),
    }
}

fn makes(at: &Path, is_executable: bool) -> io::Result<File> {
    let mode = match is_executable {
        true => ONLY_YOU_EXECUTE,
        false => ONLY_YOU,
    };
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(mode).open(at)
}

fn resolve_protected_roots(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut roots = Vec::with_capacity(dirs.len() * 2);
    for dir in dirs {
        if let Ok(real) = dir.canonicalize()
            && real != dir
        {
            roots.push(real);
        }
        roots.push(dir);
    }
    roots
}

fn touches_any(listing: &Listing, roots: &[PathBuf]) -> bool {
    lexical_is_under(&listing.within, roots)
        || listing
            .entries
            .iter()
            .any(|entry| lexical_is_under(&listing.within.join(&entry.name), roots))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn requested_touches_any(root: &Path, path: &str, protected: &[PathBuf]) -> bool {
    let requested = Path::new(path);
    let full = match requested.is_absolute() {
        true => requested.to_path_buf(),
        false => root.join(requested),
    };
    let normalized = normalize_lexical(&full);
    lexical_is_under(&normalized, protected)
}

fn matches_artifact_relative(rel: &Path, pattern: &str) -> bool {
    let mut parts = vec![];
    for part in rel.components() {
        let Component::Normal(name) = part else {
            return false;
        };
        if name.to_string_lossy().starts_with('.') {
            return false;
        }
        parts.push(name);
    }
    let pat: Vec<&str> = pattern.split('/').collect();
    if parts.len() <= pat.len() {
        return false;
    }
    parts
        .iter()
        .zip(&pat)
        .all(|(seg, expected)| *expected == "*" || *seg == std::ffi::OsStr::new(expected))
}

fn is_allowed_agent_artifact(
    listing: &Listing,
    agent_roots: &[PathBuf],
    limits: &ExportLimits,
) -> bool {
    if limits.allow_directory || limits.artifact_folders.is_empty() {
        return false;
    }
    let [
        Entry {
            name,
            kind: Kind::File { .. },
        },
    ] = listing.entries.as_slice()
    else {
        return false;
    };
    let full = listing.within.join(name);
    let Some(rel) = agent_roots
        .iter()
        .find_map(|root| full.strip_prefix(root).ok())
    else {
        return false;
    };
    limits
        .artifact_folders
        .iter()
        .any(|pattern| matches_artifact_relative(rel, pattern))
}

impl Sandbox {
    pub(super) async fn export_from_sandbox(
        &self,
        path: String,
        limits: ExportLimits,
    ) -> Outcome<Result<ExportedFile, ExportError>> {
        match self.copies(path, limits).await {
            Ok(exported) => Ok(Ok(exported)),
            Err(Stops::Refused(why)) => Ok(Err(why)),
            Err(Stops::Failed(error)) => Err(error),
        }
    }

    async fn copies(&self, path: String, limits: ExportLimits) -> Result<ExportedFile, Stops> {
        let home = self.instance.layout.home_dir();
        let path = expand_home(Some(&home), &path)
            .to_string_lossy()
            .into_owned();
        let action = SandboxAction::List {
            path: path.clone(),
            may_be_a_folder: limits.allow_directory,
        };
        let listed: Result<Listing, ExportError> = match self.send_request(action).await {
            Err(NoAnswer::IsOlder) => return Err(ExportError::WaitsForRest.into()),
            said => said.map_err(WorkerError::from)?,
        };
        let listing = listed?;
        if is_procfs(&listing.within) {
            return Err(ExportError::IsNoFile.into());
        }
        let agent_dir = self.instance.layout.agent_dir();
        let sign_ins = limits.sandbox_sign_ins.clone();
        let (agent_roots, sign_in_roots) = blocking(move || {
            let agent = resolve_protected_roots(vec![agent_dir]);
            let sign_ins = sign_ins
                .map(|dir| resolve_protected_roots(vec![dir]))
                .unwrap_or_default();
            Ok((agent, sign_ins))
        })
        .await?;
        if !sign_in_roots.is_empty() && touches_any(&listing, &sign_in_roots) {
            return Err(ExportError::IsASecret.into());
        }
        if let Some(files_root) = limits.files_root.clone() {
            let within = listing.within.clone();
            let names: Vec<String> = listing
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect();
            let touches = blocking(move || {
                Ok(path_touches_secrets(&files_root, &within)
                    || names
                        .iter()
                        .any(|name| path_touches_secrets(&files_root, &within.join(name))))
            })
            .await?;
            if touches {
                return Err(ExportError::IsASecret.into());
            }
        }
        let requested_in_agent = requested_touches_any(&self.tree.path, &path, &agent_roots);
        if (requested_in_agent || touches_any(&listing, &agent_roots))
            && !is_allowed_agent_artifact(&listing, &agent_roots, &limits)
        {
            return Err(ExportError::IsASecret.into());
        }
        let bytes = checked(&listing, &limits)?;
        let copy = self.makes_a_place(bytes).await?;
        let Listing { within, entries } = listing;
        let first = copy.join(&entries[0].name);
        for Entry { name, kind } in entries {
            let to = copy.join(&name);
            match kind {
                Kind::Folder => {
                    let mut folder = DirBuilder::new();
                    folder.mode(ONLY_YOU_EXECUTE);
                    blocking(move || folder.create(to)).await?;
                }
                Kind::File {
                    mark,
                    is_executable,
                } => {
                    let file = blocking(move || makes(&to, is_executable)).await?;
                    self.fills(file, within.join(name), mark).await?;
                }
            }
        }
        Ok(ExportedFile::copied(first, copy))
    }

    async fn fills(&self, mut to: File, file: PathBuf, mark: Mark) -> Result<(), Stops> {
        let mut from = 0;
        while from < mark.bytes {
            let action = SandboxAction::Read {
                file: file.clone(),
                mark,
                from,
            };
            let read: Result<Bytes, ExportError> = self.request(action).await?;
            let Bytes(part) = read?;
            if part.len() as u64 != (mark.bytes - from).min(PART) {
                return Err(ExportError::Changed.into());
            }
            from += part.len() as u64;
            to = blocking(move || to.write_all(&part).map(|()| to)).await?;
        }
        Ok(())
    }

    async fn makes_a_place(&self, bytes: u64) -> Result<TempDir, Stops> {
        let layout = self.instance.layout.clone();
        let makes = move || {
            layout.cleanup_stale_exports();
            let place = TempDir::new_in(&layout.exports_dir())?;
            check_room(&place, bytes)?;
            Ok(place)
        };
        blocking(makes).await
    }
}

#[cfg(test)]
mod tests;
