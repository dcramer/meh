mod instructions;
pub(crate) mod safe_files;
#[cfg(test)]
mod tests;

use instructions::{IMPORTS_SHARED, SHARED, files_that_import};
use meh_daemon_common::files::ONLY_YOU;
use meh_link::{
    api::spaces::{
        MAX_FILE_BYTES, MAX_MEMORY_BYTES, MAX_SNAPSHOT_BYTES, SPACE_IS_RUNNING, SpaceFiles,
        SpaceMemory, SpaceMemorySnapshot,
    },
    icons::sum_of,
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::SpaceId;
use safe_files::{Folder, Read};
use std::{
    collections::BTreeSet,
    fs::DirBuilder,
    io,
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
};

const OVERRIDE: &str = "AGENTS.override.md";
const MEMORY: &str = "MEMORY.md";
const FILES: &str = "files";
const READ_ONLY: u32 = 0o444;
const WRITABLE: u32 = 0o600;
const MAX_DEPTH: usize = 32;
const CHANGED: &str = "the memory changed since you opened it. Look at it again first";
const TOO_LARGE_TO_EDIT: &str = "the memory is too large to change here";

#[derive(Clone, Debug)]
pub struct SpaceFolder(PathBuf);

#[derive(Debug, thiserror::Error)]
pub enum SpaceFolderError {
    #[error("the folder of this space isn't on this device")]
    Missing,
    #[error("that path isn't one in the space's files")]
    BadPath,
    #[error("there's no file at that path")]
    NoFile,
    #[error("{0} is a link or no regular file, so meh leaves it alone")]
    Unsafe(String),
    #[error("a file can have {} MB at most", MAX_FILE_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("the memory can have {} MB at most", MAX_MEMORY_BYTES / 1024 / 1024)]
    MemoryTooLarge,
    #[error("{TOO_LARGE_TO_EDIT}")]
    TooLargeToEdit,
    #[error("{CHANGED}")]
    Changed,
    #[error("{SPACE_IS_RUNNING}")]
    Running,
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, SpaceFolderError>;

impl From<SpaceFolderError> for RpcError {
    fn from(error: SpaceFolderError) -> Self {
        let kind = match error {
            SpaceFolderError::Missing => RpcErrorKind::Gone,
            SpaceFolderError::Changed => RpcErrorKind::MovedOn,
            SpaceFolderError::Running => RpcErrorKind::NotYet,
            _ => RpcErrorKind::Other,
        };
        Self::new(kind, error.to_string())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Instructions {
    pub are_overridden: bool,
}

pub fn existing(spaces: &Path) -> io::Result<BTreeSet<SpaceId>> {
    let all = match std::fs::read_dir(spaces) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        all => all?,
    };
    let mut found = BTreeSet::new();
    for entry in all {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some(space) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
        {
            found.insert(space);
        }
    }
    Ok(found)
}

fn parts_of(path: &str) -> Result<Vec<&str>> {
    let parts: Vec<_> = path.split('/').collect();
    let is_ok = |part: &&str| !matches!(*part, "" | "." | "..") && !part.contains('\0');
    match parts.len() <= MAX_DEPTH && parts.iter().all(is_ok) {
        true => Ok(parts),
        false => Err(SpaceFolderError::BadPath),
    }
}

fn mime_of(name: &str, bytes: &[u8]) -> String {
    let known = crate::habitat::sniff_mime_of(Path::new(name), bytes);
    known.unwrap_or_else(|| "application/octet-stream".to_owned())
}

impl SpaceFolder {
    pub fn new(spaces: &Path, space: SpaceId) -> Self {
        Self(spaces.join(space.to_string()))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn exists(&self) -> bool {
        self.open().is_ok()
    }

    fn open(&self) -> Result<Folder> {
        Folder::open(&self.0)?.ok_or(SpaceFolderError::Missing)
    }

    pub fn create(&self) -> Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(ONLY_YOU)
            .create(&self.0)?;
        let root = self.open()?;
        root.make_folder(FILES)?;
        root.create_if_missing(MEMORY, WRITABLE)?;
        Ok(())
    }

    pub fn delete(&self) -> Result<()> {
        let (Some(parent), Some(name)) = (self.0.parent(), self.0.file_name()) else {
            return Err(SpaceFolderError::BadPath);
        };
        let Some(spaces) = Folder::open(parent)? else {
            return Ok(());
        };
        Ok(spaces.remove(name)?)
    }

    pub fn sync_instructions(&self, agents_md: &str) -> Result<Instructions> {
        let root = self.open()?;
        let importing = files_that_import().map(|name| (name, IMPORTS_SHARED));
        for (name, text) in [(SHARED, agents_md)].into_iter().chain(importing) {
            if !root.is_exactly(name, text.as_bytes(), READ_ONLY)? {
                root.replace(name, text.as_bytes(), READ_ONLY)?;
            }
        }
        Ok(Instructions {
            are_overridden: root.has(OVERRIDE)?,
        })
    }

    fn memory_up_to(&self, most: usize) -> Result<Read> {
        match self.open()?.read(MEMORY, most) {
            Err(SpaceFolderError::NoFile) => Ok(Read::empty()),
            read => read,
        }
    }

    pub fn memory(&self) -> Result<SpaceMemory> {
        let read = self.memory_up_to(MAX_MEMORY_BYTES)?;
        Ok(SpaceMemory {
            oversized: read.is_cut_off,
            text: read.text(),
            content_hash: read.hash,
            is_live: true,
            ..SpaceMemory::default()
        })
    }

    pub fn snapshot(&self, now_ms: u64) -> Result<SpaceMemorySnapshot> {
        let read = self.memory_up_to(MAX_SNAPSHOT_BYTES)?;
        Ok(SpaceMemorySnapshot {
            oversized: read.is_cut_off,
            text: read.text(),
            content_hash: read.hash,
            observed_at_ms: now_ms,
        })
    }

    pub fn write_memory(&self, text: &str, expected_hash: &str) -> Result<SpaceMemory> {
        if text.len() > MAX_MEMORY_BYTES {
            return Err(SpaceFolderError::MemoryTooLarge);
        }
        let now = self.memory()?;
        let new_hash = sum_of(text.as_bytes());
        if now.content_hash == new_hash {
            return Ok(now);
        }
        if now.oversized {
            return Err(SpaceFolderError::TooLargeToEdit);
        }
        if now.content_hash != expected_hash {
            return Err(SpaceFolderError::Changed);
        }
        self.open()?.replace(MEMORY, text.as_bytes(), WRITABLE)?;
        Ok(SpaceMemory {
            text: text.to_owned(),
            content_hash: new_hash,
            is_live: true,
            ..SpaceMemory::default()
        })
    }

    pub fn read_files(&self, path: &str) -> Result<SpaceFiles> {
        let files = self.open()?.folder(FILES);
        if path.is_empty() {
            let entries = match files {
                Err(SpaceFolderError::NoFile) => vec![],
                files => files?.list()?,
            };
            return Ok(SpaceFiles::Folder { entries });
        }
        let parts = parts_of(path)?;
        let (name, above) = parts.split_last().ok_or(SpaceFolderError::BadPath)?;
        let folder = above.iter().try_fold(files?, |at, name| at.folder(name))?;
        if folder.is_folder(name)? {
            let entries = folder.folder(name)?.list()?;
            return Ok(SpaceFiles::Folder { entries });
        }
        if folder.bytes_of(name)? > MAX_FILE_BYTES as u64 {
            return Err(SpaceFolderError::TooLarge);
        }
        let read = folder.read(name, MAX_FILE_BYTES)?;
        if read.is_cut_off {
            return Err(SpaceFolderError::TooLarge);
        }
        Ok(SpaceFiles::File {
            mime: mime_of(name, &read.bytes),
            content_hash: read.hash,
            bytes: Bytes(read.bytes),
        })
    }

    pub fn write_file(&self, path: &str, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(SpaceFolderError::TooLarge);
        }
        let parts = parts_of(path)?;
        let (name, above) = parts.split_last().ok_or(SpaceFolderError::BadPath)?;
        let root = self.open()?;
        let mut folder = root.make_folder(FILES)?;
        for name in above {
            folder = folder.make_folder(name)?;
        }
        folder.replace_file(name, bytes, WRITABLE)
    }

    pub fn remove_file(&self, path: &str) -> Result<()> {
        let parts = parts_of(path)?;
        let (name, above) = parts.split_last().ok_or(SpaceFolderError::BadPath)?;
        let files = self.open()?.folder(FILES);
        let folder =
            files.and_then(|files| above.iter().try_fold(files, |at, name| at.folder(name)));
        match folder {
            Err(SpaceFolderError::NoFile) => Ok(()),
            folder => Ok(folder?.remove(*name)?),
        }
    }
}
