use crate::habitat::exported_file::{ExportError, resolve_path};
use meh_link::pairing::Bytes;
use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, Metadata},
    os::unix::fs::{FileExt as _, MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

pub const MAX_ENTRIES: usize = 20_000;
pub const MAX_DEPTH: usize = 32;
pub const CHUNK_BYTES: u64 = 8 * 1024 * 1024;
const EXEC_MODE_BITS: u32 = 0o111;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFingerprint {
    #[serde(rename = "file")]
    inode: u64,
    #[serde(rename = "changed")]
    mtime: (i64, i64),
    pub bytes: u64,
}

impl FileFingerprint {
    fn from_metadata(meta: &Metadata) -> Self {
        Self {
            inode: meta.ino(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            bytes: meta.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    File {
        #[serde(rename = "mark")]
        fingerprint: FileFingerprint,
        is_executable: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    #[serde(rename = "within")]
    pub base_dir: PathBuf,
    pub entries: Vec<Entry>,
}

fn entry(name: &Path, meta: &Metadata) -> Result<Entry, ExportError> {
    let shown = name.to_string_lossy().into_owned();
    let kind = match (name.to_str(), meta.is_dir(), meta.is_file()) {
        (Some(_), true, _) => EntryKind::Folder,
        (Some(_), _, true) => EntryKind::File {
            fingerprint: FileFingerprint::from_metadata(meta),
            is_executable: meta.mode() & EXEC_MODE_BITS != 0,
        },
        _ => return Err(ExportError::UnsupportedEntry { name: shown }),
    };
    Ok(Entry { name: shown, kind })
}

pub fn list(root: &Path, given: &str, allow_directory: bool) -> Result<Listing, ExportError> {
    let gone = |_| ExportError::Changed;
    let found = resolve_path(root, given, allow_directory)?;
    let (Some(base_dir), Some(name)) = (found.parent(), found.file_name()) else {
        return Err(ExportError::NotRegularFile);
    };
    let meta = found.symlink_metadata().map_err(gone)?;
    let mut entries = vec![entry(Path::new(name), &meta)?];
    let mut next = 0;
    while let Some(one) = entries.get(next) {
        next += 1;
        if one.kind != EntryKind::Folder {
            continue;
        }
        let folder = PathBuf::from(&one.name);
        if folder.components().count() > MAX_DEPTH {
            return Err(ExportError::TooManyEntries);
        }
        for its in fs::read_dir(base_dir.join(&folder)).map_err(gone)? {
            let its = its.map_err(gone)?;
            let meta = its.metadata().map_err(gone)?;
            entries.push(entry(&folder.join(its.file_name()), &meta)?);
            if entries.len() > MAX_ENTRIES {
                return Err(ExportError::TooManyEntries);
            }
        }
    }
    Ok(Listing {
        base_dir: base_dir.to_owned(),
        entries,
    })
}

pub fn read(file: &Path, fingerprint: FileFingerprint, offset: u64) -> Result<Bytes, ExportError> {
    let gone = |_| ExportError::Changed;
    let never_waits = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(never_waits.bits().cast_signed())
        .open(file)
        .map_err(gone)?;
    let meta = file.metadata().map_err(gone)?;
    if !meta.is_file() || FileFingerprint::from_metadata(&meta) != fingerprint {
        return Err(ExportError::Changed);
    }
    let count = fingerprint.bytes.saturating_sub(offset).min(CHUNK_BYTES);
    let mut chunk = vec![0; count as usize];
    file.read_exact_at(&mut chunk, offset).map_err(gone)?;
    Ok(Bytes(chunk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::symlink, net::UnixListener};

    fn an_app() -> meh_testing::TestDir {
        let folder = meh_testing::TestDir::new();
        fs::create_dir_all(folder.join("build/Toy.app/Frameworks")).unwrap();
        fs::write(folder.join("build/Toy.app/Toy"), "runs").unwrap();
        fs::write(folder.join("build/Toy.app/Frameworks/Kit"), "helps").unwrap();
        folder
    }

    #[test]
    fn a_folder_is_listed_from_its_own_name_on() {
        let folder = an_app();
        let listing = list(&folder, "build/Toy.app", true).unwrap();
        assert_eq!(
            listing.base_dir,
            folder.join("build").canonicalize().unwrap()
        );
        let mut names: Vec<_> = listing.entries.iter().map(|it| &*it.name).collect();
        assert_eq!(names[0], "Toy.app");
        names.sort_unstable();
        let all = [
            "Toy.app",
            "Toy.app/Frameworks",
            "Toy.app/Frameworks/Kit",
            "Toy.app/Toy",
        ];
        assert_eq!(names, all);
        let refused = list(&folder, "build/Toy.app", false);
        assert_eq!(refused, Err(ExportError::IsDirectory));
    }

    #[test]
    fn a_link_or_a_socket_in_it_refuses_all_of_it() {
        for name in ["link", "socket"] {
            let folder = an_app();
            let at = folder.join("build/Toy.app/Frameworks").join(name);
            let _listens = match name {
                "link" => symlink("/etc/hosts", &at).map(|()| None).unwrap(),
                _ => Some(UnixListener::bind(&at).unwrap()),
            };
            let name = format!("Toy.app/Frameworks/{name}");
            let refused = list(&folder, "build/Toy.app", true);
            assert_eq!(refused, Err(ExportError::UnsupportedEntry { name }));
        }
    }

    #[test]
    fn a_file_is_read_in_parts_only_while_its_the_one_that_was_listed() {
        let folder = meh_testing::TestDir::new();
        let file = folder.join("big");
        let bytes: Vec<u8> = (0..CHUNK_BYTES + 3).map(|at| (at % 251) as u8).collect();
        fs::write(&file, &bytes).unwrap();
        let Listing { entries, .. } = list(&folder, "big", false).unwrap();
        let [
            Entry {
                kind: EntryKind::File { fingerprint, .. },
                ..
            },
        ] = entries.as_slice()
        else {
            panic!("{entries:?}");
        };
        let chunk = |offset| read(&file, *fingerprint, offset).map(|Bytes(chunk)| chunk);
        let all = [chunk(0).unwrap(), chunk(CHUNK_BYTES).unwrap()];
        assert_eq!(all.each_ref().map(Vec::len), [CHUNK_BYTES as usize, 3]);
        assert!(all.concat() == bytes);

        fs::write(&file, "smaller").unwrap();
        assert_eq!(chunk(0), Err(ExportError::Changed));
        fs::remove_file(&file).unwrap();
        symlink("/etc/hosts", &file).unwrap();
        assert_eq!(chunk(0), Err(ExportError::Changed));
    }
}
