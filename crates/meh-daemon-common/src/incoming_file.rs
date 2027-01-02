use crate::disk_reserve::describe_write_error;
use meh_link::build::{Build, hex};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
};

const TEMP_FILE_PREFIX: &str = "sent-";

#[derive(Debug, PartialEq)]
pub struct ReceivedFile {
    path: PathBuf,
    sum: String,
}

impl ReceivedFile {
    pub fn stage_from(folder: &Path, sum: String, source: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(format!("{TEMP_FILE_PREFIX}{:x}", rand::random::<u64>()));
        let staged = Self { path, sum };
        if std::fs::hard_link(source, &staged.path).is_err() {
            std::fs::copy(source, &staged.path)?;
        }
        Ok(staged)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sum(&self) -> &str {
        &self.sum
    }
}

impl Drop for ReceivedFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn clear_temp_files(folder: &Path) {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    for file in files {
        if file
            .file_name()
            .to_string_lossy()
            .starts_with(TEMP_FILE_PREFIX)
        {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

pub struct IncomingFile {
    file: std::fs::File,
    size: u64,
    sum: String,
    offset: u64,
    hash: Sha256,
}

impl IncomingFile {
    pub fn start(path: &Path, size: u64, sum: &str) -> io::Result<Self> {
        Ok(Self {
            file: std::fs::File::create_new(path)?,
            size,
            sum: sum.to_owned(),
            offset: 0,
            hash: Sha256::new(),
        })
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn is_complete(&self) -> bool {
        self.offset == self.size
    }

    fn is_next_chunk(&self, offset: u64, bytes: &[u8]) -> bool {
        let end = offset.checked_add(bytes.len() as u64);
        offset == self.offset && !bytes.is_empty() && end.is_some_and(|end| end <= self.size)
    }

    pub fn write_chunk(&mut self, offset: u64, bytes: &[u8]) -> Result<bool, String> {
        if !self.is_next_chunk(offset, bytes) {
            return Err("part of the file was lost. Send it again".to_owned());
        }
        self.file
            .write_all(bytes)
            .map_err(|e| describe_write_error(&e))?;
        self.hash.update(bytes);
        self.offset += bytes.len() as u64;
        Ok(self.is_complete())
    }

    pub fn finish(self) -> Result<(), String> {
        self.file.sync_all().map_err(|e| describe_write_error(&e))?;
        match hex(self.hash) == self.sum {
            true => Ok(()),
            false => Err("the file was damaged during the transfer. Send it again".to_owned()),
        }
    }
}

pub struct IncomingBuild {
    build: Build,
    received: ReceivedFile,
    file: IncomingFile,
}

impl IncomingBuild {
    pub fn start(folder: &Path, build: Build) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(format!("{TEMP_FILE_PREFIX}{:x}", rand::random::<u64>()));
        let file = IncomingFile::start(&path, build.size, &build.sum)?;
        let sum = build.sum.clone();
        Ok(Self {
            build,
            received: ReceivedFile { path, sum },
            file,
        })
    }

    pub fn matches_build(&self, build: &Build) -> bool {
        self.build.sum == build.sum && self.build.size == build.size
    }

    pub fn offset(&self) -> u64 {
        self.file.offset()
    }

    pub fn is_next_chunk(&self, offset: u64, bytes: &[u8]) -> bool {
        self.file.is_next_chunk(offset, bytes)
    }

    pub fn write_chunk(&mut self, offset: u64, bytes: &[u8]) -> Result<bool, String> {
        self.file.write_chunk(offset, bytes)
    }

    pub fn finish(self) -> Result<(Build, ReceivedFile), String> {
        self.file.finish()?;
        Ok((self.build, self.received))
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
        let folder = meh_testing::TestDir::new();
        std::fs::write(folder.join("whole"), "a new mehd").unwrap();
        let sum = sum_of(&folder.join("whole")).unwrap();

        let mut incoming = IncomingBuild::start(&folder, build(&sum, 10)).unwrap();
        assert_eq!(incoming.write_chunk(0, b"a new "), Ok(false));
        assert!(
            incoming.write_chunk(0, b"a new ").is_err(),
            "it's there already"
        );
        assert!(incoming.write_chunk(7, b"ehd").is_err(), "one is missing");
        assert!(
            incoming.write_chunk(6, b"mehd!").is_err(),
            "that's too much"
        );
        assert!(incoming.write_chunk(6, b"").is_err());
        assert_eq!(incoming.write_chunk(6, b"mehd"), Ok(true));
        let (_, received) = incoming.finish().unwrap();
        assert_eq!(std::fs::read(received.path()).unwrap(), b"a new mehd");

        let mut other = IncomingBuild::start(&folder, build(&sum, 10)).unwrap();
        assert_eq!(other.write_chunk(0, b"an old one"), Ok(true));
        assert!(other.finish().is_err());
        let left = || std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(left(), 2, "the damaged one is gone");
        clear_temp_files(&folder);
        assert_eq!(left(), 1, "only the original is left");
    }
}
