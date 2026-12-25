use crate::disk_reserve::describe_write_error;
use meh_link::build::{Build, hex};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
};

const SENT: &str = "sent-";

#[derive(Debug, PartialEq)]
pub struct SentFile {
    path: PathBuf,
    sum: String,
}

impl SentFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sum(&self) -> &str {
        &self.sum
    }
}

impl Drop for SentFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn clear(folder: &Path) {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    for file in files {
        if file.file_name().to_string_lossy().starts_with(SENT) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

pub struct Incoming {
    file: std::fs::File,
    size: u64,
    sum: String,
    at: u64,
    hash: Sha256,
}

impl Incoming {
    pub fn start(path: &Path, size: u64, sum: &str) -> io::Result<Self> {
        Ok(Self {
            file: std::fs::File::create_new(path)?,
            size,
            sum: sum.to_owned(),
            at: 0,
            hash: Sha256::new(),
        })
    }

    pub fn at(&self) -> u64 {
        self.at
    }

    pub fn is_whole(&self) -> bool {
        self.at == self.size
    }

    fn is_next(&self, at: u64, bytes: &[u8]) -> bool {
        let end = at.checked_add(bytes.len() as u64);
        at == self.at && !bytes.is_empty() && end.is_some_and(|end| end <= self.size)
    }

    pub fn take(&mut self, at: u64, bytes: &[u8]) -> Result<bool, String> {
        if !self.is_next(at, bytes) {
            return Err("a part of it got lost. Send it again".to_owned());
        }
        self.file
            .write_all(bytes)
            .map_err(|e| describe_write_error(&e))?;
        self.hash.update(bytes);
        self.at += bytes.len() as u64;
        Ok(self.is_whole())
    }

    pub fn finish(self) -> Result<(), String> {
        self.file.sync_all().map_err(|e| describe_write_error(&e))?;
        match hex(self.hash) == self.sum {
            true => Ok(()),
            false => Err("it was damaged on the way. Send it again".to_owned()),
        }
    }
}

pub struct Arriving {
    build: Build,
    sent: SentFile,
    incoming: Incoming,
}

impl Arriving {
    pub fn start(folder: &Path, build: Build) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(format!("{SENT}{:x}", rand::random::<u64>()));
        let incoming = Incoming::start(&path, build.size, &build.sum)?;
        let sum = build.sum.clone();
        Ok(Self {
            build,
            sent: SentFile { path, sum },
            incoming,
        })
    }

    pub fn is_for(&self, build: &Build) -> bool {
        self.build.sum == build.sum && self.build.size == build.size
    }

    pub fn at(&self) -> u64 {
        self.incoming.at()
    }

    pub fn is_next(&self, at: u64, bytes: &[u8]) -> bool {
        self.incoming.is_next(at, bytes)
    }

    pub fn take(&mut self, at: u64, bytes: &[u8]) -> Result<bool, String> {
        self.incoming.take(at, bytes)
    }

    pub fn finish(self) -> Result<(Build, SentFile), String> {
        self.incoming.finish()?;
        Ok((self.build, self.sent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::build::sum_of;

    fn build(sum: &str, size: u64) -> Build {
        Build {
            file: "mehd-linux-x64".into(),
            version: "0.1.0-dev.2".into(),
            sum: sum.into(),
            size,
            ..Build::default()
        }
    }

    #[test]
    fn only_all_of_it_in_order_is_kept() {
        let folder = meh_testing::Folder::new();
        std::fs::write(folder.join("whole"), "a new mehd").unwrap();
        let sum = sum_of(&folder.join("whole")).unwrap();

        let mut arriving = Arriving::start(&folder, build(&sum, 10)).unwrap();
        assert_eq!(arriving.take(0, b"a new "), Ok(false));
        assert!(arriving.take(0, b"a new ").is_err(), "it's there already");
        assert!(arriving.take(7, b"ehd").is_err(), "one is missing");
        assert!(arriving.take(6, b"mehd!").is_err(), "that's too much");
        assert!(arriving.take(6, b"").is_err());
        assert_eq!(arriving.take(6, b"mehd"), Ok(true));
        let (_, sent) = arriving.finish().unwrap();
        assert_eq!(std::fs::read(sent.path()).unwrap(), b"a new mehd");

        let mut other = Arriving::start(&folder, build(&sum, 10)).unwrap();
        assert_eq!(other.take(0, b"an old one"), Ok(true));
        assert!(other.finish().is_err());
        let left = || std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(left(), 2, "the damaged one is gone");
        clear(&folder);
        assert_eq!(left(), 1, "only the original is left");
    }
}
