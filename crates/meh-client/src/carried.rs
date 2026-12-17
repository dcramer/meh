use meh_link::{
    build::{Build, Proof, sum_of},
    release::VERSION,
};
use std::path::{Path, PathBuf};

const NAMES: [&str; 4] = [
    "mehd-linux-x64",
    "mehd-linux-arm64",
    "mehd-darwin-x64",
    "mehd-darwin-arm64",
];

pub const BUILT_HERE: &str = match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
    (false, false) => NAMES[0],
    (false, true) => NAMES[1],
    (true, false) => NAMES[2],
    (true, true) => NAMES[3],
};

#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub path: PathBuf,
    pub build: Build,
}

pub fn all() -> Vec<Carried> {
    let version = version();
    let paths = NAMES.iter().filter_map(|name| find(name));
    paths.filter_map(|path| read(&path, &version)).collect()
}

pub fn version() -> String {
    given().map_or_else(|| VERSION.to_owned(), |(_, version)| version)
}

pub fn find(name: &str) -> Option<PathBuf> {
    match given() {
        Some((path, _)) => Some(path).filter(|path| path.file_name().is_some_and(|it| it == name)),
        None => crate::setup::brought(name),
    }
}

fn given() -> Option<(PathBuf, String)> {
    let path = std::env::var_os("MEH_CARRIES").map(PathBuf::from);
    path.zip(std::env::var("MEH_CARRIES_VERSION").ok())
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
