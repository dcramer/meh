use meh_link::{
    build::{Build, sum_of},
    release::VERSION,
};
use meh_proto::system::System;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct BundledBuild {
    pub path: PathBuf,
    pub build: Build,
}

impl BundledBuild {
    pub fn as_it_is_now(mut self) -> Option<Self> {
        self.build.sum = sum_of(&self.path).ok()?;
        self.build.size = self.path.metadata().ok()?.len();
        Some(self)
    }

    pub async fn is_whole(&self) -> bool {
        let there = self.clone();
        let sum = meh_telemetry::blocking(move || sum_of(&there.path)).await;
        matches!(sum, Ok(Ok(sum)) if sum == self.build.sum)
    }
}

pub fn all() -> Vec<BundledBuild> {
    let version = version();
    let paths = System::ALL.iter().filter_map(|system| find(system.mehd()));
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

fn read(path: &Path, version: &str) -> Option<BundledBuild> {
    let build = Build {
        file: path.file_name()?.to_str()?.to_owned(),
        version: version.to_owned(),
        number: None,
        sum: sum_of(path).ok()?,
        size: path.metadata().ok()?.len(),
        proof: None,
        channel: None,
        goes: false,
    };
    let path = path.to_owned();
    Some(BundledBuild { path, build })
}
