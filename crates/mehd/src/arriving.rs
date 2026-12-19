use crate::spare::why_not_written;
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

pub struct Arriving {
    build: Build,
    file: std::fs::File,
    sent: SentFile,
    at: u64,
    hash: Sha256,
}

impl Arriving {
    pub fn start(folder: &Path, build: Build) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(format!("{SENT}{:x}", rand::random::<u64>()));
        let file = std::fs::File::create_new(&path)?;
        let sum = build.sum.clone();
        Ok(Self {
            build,
            file,
            sent: SentFile { path, sum },
            at: 0,
            hash: Sha256::new(),
        })
    }

    pub fn is_for(&self, build: &Build) -> bool {
        self.build.sum == build.sum && self.build.size == build.size
    }

    pub fn at(&self) -> u64 {
        self.at
    }

    pub fn is_next(&self, at: u64, bytes: &[u8]) -> bool {
        let end = at.checked_add(bytes.len() as u64);
        at == self.at && !bytes.is_empty() && end.is_some_and(|end| end <= self.build.size)
    }

    pub fn take(&mut self, at: u64, bytes: &[u8]) -> Result<bool, String> {
        if !self.is_next(at, bytes) {
            return Err("a part of it got lost. Send it again".to_owned());
        }
        self.file
            .write_all(bytes)
            .map_err(|e| why_not_written(&e))?;
        self.hash.update(bytes);
        self.at += bytes.len() as u64;
        Ok(self.at == self.build.size)
    }

    pub fn finish(self) -> Result<(Build, SentFile), String> {
        self.file.sync_all().map_err(|e| why_not_written(&e))?;
        if hex(self.hash) != self.build.sum {
            return Err("it was damaged on the way. Send it again".to_owned());
        }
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
            proof: None,
        }
    }

    #[test]
    fn only_all_of_it_in_order_is_kept() {
        let folder = std::env::temp_dir().join(format!("meh-parts-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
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
        std::fs::remove_dir_all(folder).unwrap();
    }
}
