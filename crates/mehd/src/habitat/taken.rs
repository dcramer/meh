use meh_link::pairing::Bytes;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

pub const LARGEST_TAKEN_OUT: u64 = 40 * 1024 * 1024;

pub enum Taken {
    At(PathBuf),
    Copied(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotTaken {
    IsMissing,
    IsAFolder,
    IsNoFile,
    IsTooBig,
}

pub fn find_file(root: &Path, given: &str) -> Result<PathBuf, NotTaken> {
    let found = root.join(given).canonicalize();
    let found = found.map_err(|_| NotTaken::IsMissing)?;
    if found.is_dir() {
        return Err(NotTaken::IsAFolder);
    }
    match found.is_file() {
        true => Ok(found),
        false => Err(NotTaken::IsNoFile),
    }
}

pub fn read_up_to(most: u64, path: &Path) -> Result<Vec<u8>, NotTaken> {
    let mut bytes = vec![];
    let file = File::open(path).map_err(|_| NotTaken::IsMissing)?;
    let read = file.take(most.saturating_add(1)).read_to_end(&mut bytes);
    match read.map_err(|_| NotTaken::IsNoFile)? as u64 > most {
        true => Err(NotTaken::IsTooBig),
        false => Ok(bytes),
    }
}

pub fn read_file_in(root: &Path, given: &str) -> Result<Bytes, NotTaken> {
    read_up_to(LARGEST_TAKEN_OUT, &find_file(root, given)?).map(Bytes)
}
