use crate::temp_dir::TempDir;
use meh_link::size::words;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

const LARGEST_APP: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Wants {
    pub may_be_a_folder: bool,
    pub most_bytes: u64,
}

impl Wants {
    pub const AN_APP: Self = Self {
        may_be_a_folder: true,
        most_bytes: LARGEST_APP,
    };

    pub const fn a_file(most_bytes: u64) -> Self {
        Self {
            may_be_a_folder: false,
            most_bytes,
        }
    }
}

#[derive(Debug)]
pub struct Taken {
    path: PathBuf,
    copy: Option<TempDir>,
}

impl Taken {
    pub fn at(path: PathBuf) -> Self {
        Self { path, copy: None }
    }

    pub fn copied(path: PathBuf, within: TempDir) -> Self {
        Self {
            path,
            copy: Some(within),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_a_copy(&self) -> bool {
        self.copy.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotTaken {
    IsMissing,
    IsAFolder,
    IsNoFile,
    IsTooBig { bytes: u64, most: u64 },
    HasTooMany,
    Holds { name: String },
    Changed,
    WaitsForRest,
    IsASecret,
}

impl NotTaken {
    pub fn about(&self, given: &str) -> String {
        match self {
            Self::IsMissing => format!("there's no file {given}"),
            Self::IsAFolder => format!("{given} is a folder"),
            Self::IsNoFile => format!("{given} isn't a file"),
            Self::IsTooBig { bytes, most } => {
                let (its, most) = (words(*bytes), words(*most));
                format!("{given} is {its}, and it can be {most} at most")
            }
            Self::HasTooMany => format!("{given} has too many files in it"),
            Self::Holds { name } => {
                format!("{given} has {name} in it, which is a link or no plain file")
            }
            Self::Changed => format!("{given} changed while it was copied"),
            Self::WaitsForRest => "this sandbox is from before meh was updated, and can't do that \
                 yet. It works once the thread has rested for a while"
                .to_owned(),
            Self::IsASecret => "a key the person gave you stays in its file".to_owned(),
        }
    }
}

pub fn find(root: &Path, given: &str, may_be_a_folder: bool) -> Result<PathBuf, NotTaken> {
    let found = root.join(given).canonicalize();
    let found = found.map_err(|_| NotTaken::IsMissing)?;
    match (found.is_dir(), found.is_file()) {
        (true, _) if may_be_a_folder => Ok(found),
        (true, _) => Err(NotTaken::IsAFolder),
        (_, true) => Ok(found),
        _ => Err(NotTaken::IsNoFile),
    }
}

pub fn read_up_to(most: u64, path: &Path) -> Result<Vec<u8>, NotTaken> {
    let mut read = vec![];
    let file = File::open(path).map_err(|_| NotTaken::IsMissing)?;
    let bytes = file.metadata().map_or(0, |is| is.len());
    let all = file.take(most.saturating_add(1)).read_to_end(&mut read);
    match all.map_err(|_| NotTaken::IsNoFile)? as u64 > most {
        true => Err(NotTaken::IsTooBig { bytes, most }),
        false => Ok(read),
    }
}
