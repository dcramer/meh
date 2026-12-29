use crate::habitat::exported_file::{ExportError, resolve_path};
use meh_link::pairing::Bytes;
use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, Metadata},
    os::unix::fs::{FileExt as _, MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

pub const MOST_ENTRIES: usize = 20_000;
pub const DEEPEST: usize = 32;
pub const PART: u64 = 8 * 1024 * 1024;
const ANY_EXECUTES: u32 = 0o111;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    file: u64,
    changed: (i64, i64),
    pub bytes: u64,
}

impl Mark {
    fn of(is: &Metadata) -> Self {
        Self {
            file: is.ino(),
            changed: (is.mtime(), is.mtime_nsec()),
            bytes: is.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Folder,
    File { mark: Mark, is_executable: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub within: PathBuf,
    pub entries: Vec<Entry>,
}

fn entry(name: &Path, is: &Metadata) -> Result<Entry, ExportError> {
    let shown = name.to_string_lossy().into_owned();
    let kind = match (name.to_str(), is.is_dir(), is.is_file()) {
        (Some(_), true, _) => Kind::Folder,
        (Some(_), _, true) => Kind::File {
            mark: Mark::of(is),
            is_executable: is.mode() & ANY_EXECUTES != 0,
        },
        _ => return Err(ExportError::Holds { name: shown }),
    };
    Ok(Entry { name: shown, kind })
}

pub fn list(root: &Path, given: &str, may_be_a_folder: bool) -> Result<Listing, ExportError> {
    let gone = |_| ExportError::Changed;
    let found = resolve_path(root, given, may_be_a_folder)?;
    let (Some(within), Some(name)) = (found.parent(), found.file_name()) else {
        return Err(ExportError::IsNoFile);
    };
    let is = found.symlink_metadata().map_err(gone)?;
    let mut entries = vec![entry(Path::new(name), &is)?];
    let mut next = 0;
    while let Some(one) = entries.get(next) {
        next += 1;
        if one.kind != Kind::Folder {
            continue;
        }
        let folder = PathBuf::from(&one.name);
        if folder.components().count() > DEEPEST {
            return Err(ExportError::HasTooMany);
        }
        for its in fs::read_dir(within.join(&folder)).map_err(gone)? {
            let its = its.map_err(gone)?;
            let is = its.metadata().map_err(gone)?;
            entries.push(entry(&folder.join(its.file_name()), &is)?);
            if entries.len() > MOST_ENTRIES {
                return Err(ExportError::HasTooMany);
            }
        }
    }
    Ok(Listing {
        within: within.to_owned(),
        entries,
    })
}

pub fn read(file: &Path, mark: Mark, from: u64) -> Result<Bytes, ExportError> {
    let gone = |_| ExportError::Changed;
    let never_waits = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(never_waits.bits().cast_signed())
        .open(file)
        .map_err(gone)?;
    let is = file.metadata().map_err(gone)?;
    if !is.is_file() || Mark::of(&is) != mark {
        return Err(ExportError::Changed);
    }
    let most = mark.bytes.saturating_sub(from).min(PART);
    let mut part = vec![0; most as usize];
    file.read_exact_at(&mut part, from).map_err(gone)?;
    Ok(Bytes(part))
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
        assert_eq!(listing.within, folder.join("build").canonicalize().unwrap());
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
        assert_eq!(refused, Err(ExportError::IsAFolder));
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
            assert_eq!(refused, Err(ExportError::Holds { name }));
        }
    }

    #[test]
    fn a_file_is_read_in_parts_only_while_its_the_one_that_was_listed() {
        let folder = meh_testing::TestDir::new();
        let file = folder.join("big");
        let bytes: Vec<u8> = (0..PART + 3).map(|at| (at % 251) as u8).collect();
        fs::write(&file, &bytes).unwrap();
        let Listing { entries, .. } = list(&folder, "big", false).unwrap();
        let [
            Entry {
                kind: Kind::File { mark, .. },
                ..
            },
        ] = entries.as_slice()
        else {
            panic!("{entries:?}");
        };
        let part = |from| read(&file, *mark, from).map(|Bytes(part)| part);
        let all = [part(0).unwrap(), part(PART).unwrap()];
        assert_eq!(all.each_ref().map(Vec::len), [PART as usize, 3]);
        assert!(all.concat() == bytes);

        fs::write(&file, "smaller").unwrap();
        assert_eq!(part(0), Err(ExportError::Changed));
        fs::remove_file(&file).unwrap();
        symlink("/etc/hosts", &file).unwrap();
        assert_eq!(part(0), Err(ExportError::Changed));
    }
}
