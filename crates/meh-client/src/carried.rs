use meh_link::{
    build::{Build, KINDS, PART, Proof, pack, sum_of},
    release::VERSION,
};
use std::{
    io::{self, SeekFrom},
    path::{Path, PathBuf},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
};

pub const BUILT_HERE: &str = match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
    (false, false) => KINDS[0],
    (false, true) => KINDS[1],
    (true, false) => KINDS[2],
    (true, true) => KINDS[3],
};

#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub path: PathBuf,
    pub build: Build,
}

pub struct Parts {
    file: File,
    size: u64,
}

impl Carried {
    pub async fn open(&self) -> io::Result<Parts> {
        let file = File::open(&self.path).await?;
        let size = self.build.size;
        if file.metadata().await?.len() != size {
            let why = "it changed since this app opened. Restart the app first";
            return Err(io::Error::other(why));
        }
        Ok(Parts { file, size })
    }
}

impl Parts {
    pub async fn plain(&mut self, at: u64) -> io::Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(at)).await?;
        let left = self.size.saturating_sub(at).min(PART as u64);
        let mut bytes = vec![0; usize::try_from(left).unwrap_or(PART)];
        self.file.read_exact(&mut bytes).await?;
        Ok(bytes)
    }

    pub async fn packed(&mut self, at: u64) -> io::Result<Vec<u8>> {
        pack(&self.plain(at).await?)
    }
}

pub fn all() -> Vec<Carried> {
    let version = version();
    let paths = KINDS.iter().filter_map(|name| find(name));
    paths.filter_map(|path| read(&path, &version)).collect()
}

pub fn version() -> String {
    given().map_or_else(|| VERSION.to_owned(), |(_, version)| version)
}

pub fn find(name: &str) -> Option<PathBuf> {
    match given() {
        Some((folder, _)) => Some(folder.join(name)).filter(|path| path.is_file()),
        None => crate::setup::brought(name),
    }
}

fn given() -> Option<(PathBuf, String)> {
    let folder = std::env::var_os("MEH_CARRIES").map(PathBuf::from);
    folder.zip(std::env::var("MEH_CARRIES_VERSION").ok())
}

pub fn prove(all: &mut [Carried], proof: Option<&Proof>) {
    for carried in all {
        carried.build.proof = proof.cloned();
    }
}

fn read(path: &Path, version: &str) -> Option<Carried> {
    let build = Build {
        file: path.file_name()?.to_str()?.to_owned(),
        version: version.to_owned(),
        sum: sum_of(path).ok()?,
        size: path.metadata().ok()?.len(),
        proof: None,
    };
    let path = path.to_owned();
    Some(Carried { path, build })
}
