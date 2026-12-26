use super::{
    inside::parts::{DEEPEST, Entry, Kind, Listing, MOST_ENTRIES, Mark, PART},
    instance::{Outcome, Sandbox},
    older,
    requests::SandboxAction,
};
use crate::{
    disk_reserve::{check_room, describe_write_error},
    habitat::exported_file::{ExportError, ExportLimits, ExportedFile},
    runner::NoAnswer,
    temp_dir::TempDir,
    worker::WorkerError,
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

fn checked(listing: &Listing, limits: ExportLimits) -> Result<u64, ExportError> {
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

impl Sandbox {
    pub(super) async fn carries_out(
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
        let action = SandboxAction::List {
            path: path.clone(),
            may_be_a_folder: limits.allow_directory,
        };
        let listed: Result<Listing, ExportError> = match self.send_request(action).await {
            Err(NoAnswer::IsOlder) => {
                let bytes = older::take_out(self, path.clone(), limits).await?;
                return self.keeps(path, bytes).await;
            }
            said => said.map_err(WorkerError::from)?,
        };
        let listing = listed?;
        let bytes = checked(&listing, limits)?;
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

    async fn keeps(&self, path: String, bytes: Vec<u8>) -> Result<ExportedFile, Stops> {
        let copy = self.makes_a_place(bytes.len() as u64).await?;
        let name = Path::new(&path).file_name().ok_or(ExportError::IsNoFile)?;
        let to = copy.join(name);
        let at = to.clone();
        blocking(move || makes(&to, false)?.write_all(&bytes)).await?;
        Ok(ExportedFile::copied(at, copy))
    }

    async fn makes_a_place(&self, bytes: u64) -> Result<TempDir, Stops> {
        let layout = self.instance.room.clone();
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
