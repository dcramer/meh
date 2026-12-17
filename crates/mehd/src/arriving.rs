use meh_link::build::{Build, hex};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
};

pub const FILE: &str = "arriving";

pub struct Arriving {
    build: Build,
    file: std::fs::File,
    path: PathBuf,
    at: u64,
    hash: Sha256,
}

impl Arriving {
    pub fn start(folder: &Path, build: Build) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(FILE);
        Ok(Self {
            build,
            file: std::fs::File::create(&path)?,
            path,
            at: 0,
            hash: Sha256::new(),
        })
    }

    pub fn take(&mut self, at: u64, bytes: &[u8]) -> Result<bool, String> {
        let end = at + bytes.len() as u64;
        if at != self.at || end > self.build.size || bytes.is_empty() {
            return Err("a part of it got lost. Send it again".to_owned());
        }
        self.file.write_all(bytes).map_err(|e| e.to_string())?;
        self.hash.update(bytes);
        self.at = end;
        Ok(end == self.build.size)
    }

    pub fn finish(self) -> Result<(Build, PathBuf), String> {
        self.file.sync_all().map_err(|e| e.to_string())?;
        if hex(self.hash) != self.build.sum {
            let _ = std::fs::remove_file(&self.path);
            return Err("it was damaged on the way. Send it again".to_owned());
        }
        Ok((self.build, self.path))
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
        let (_, path) = arriving.finish().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"a new mehd");

        let mut other = Arriving::start(&folder, build(&sum, 10)).unwrap();
        assert_eq!(other.take(0, b"an old one"), Ok(true));
        assert!(other.finish().is_err());
        assert!(!folder.join("arriving").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
