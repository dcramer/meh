use crate::{
    git::{self, GitError, Result, run, run_within},
    scratch::Scratch,
};
use meh_link::pairing::Bytes;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, File},
    path::Path,
    process::Command,
    time::Duration,
};

pub const MOST_PACKED: usize = 40 * 1024 * 1024;
const LARGEST_IN_MEMORY: &str = "512m";
const NOTHING: &str = "/dev/null";
const NOT_A_FILE: &str = "/dev/null/none";
const OBJECTS_AT: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Packed {
    pub commit: String,
    pub objects: Bytes,
}

pub fn exact() -> Command {
    let mut git = git::command();
    git.env("GIT_GRAFT_FILE", NOT_A_FILE)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1");
    git
}

pub fn without_settings() -> Command {
    let mut git = exact();
    for name in [
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_DEFAULT_HASH",
        "GIT_DEFAULT_REF_FORMAT",
        "GIT_TEMPLATE_DIR",
    ] {
        git.env_remove(name);
    }
    for name in [
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "HOME",
        "XDG_CONFIG_HOME",
    ] {
        git.env(name, NOTHING);
    }
    git.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1");
    git
}

pub fn limited(mut git: Command) -> Command {
    git.env("GIT_ALLOC_LIMIT", LARGEST_IN_MEMORY);
    git
}

pub fn is_full_id(commit: &str) -> bool {
    let is_hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    commit.len() == 40 && commit.bytes().all(is_hex)
}

pub fn fed<S: AsRef<OsStr>>(
    limit: Duration,
    mut git: Command,
    dir: &Path,
    input: &[u8],
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    let scratch = Scratch::new()?;
    let file = scratch.join("input");
    fs::write(&file, input)?;
    git.stdin(File::open(file)?);
    run_within(limit, git, dir, args)
}

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);

pub fn existing(dir: &Path, objects: &[String]) -> Result<HashSet<String>> {
    let ask = ["cat-file", "--batch-check=%(objectname)"];
    let said = fed(
        ANSWERS_WITHIN,
        exact(),
        dir,
        objects.join("\n").as_bytes(),
        ask,
    )?;
    let said = String::from_utf8_lossy(&said);
    Ok(said
        .lines()
        .filter(|it| is_full_id(it))
        .map(str::to_owned)
        .collect())
}

pub fn change_refs(git: Command, dir: &Path, changes: &[String]) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let ask = ["update-ref", "-m", "meh", "--stdin", "-z"];
    fed(ANSWERS_WITHIN, git, dir, changes.concat().as_bytes(), ask).map(drop)
}

pub fn pack(dir: &Path, commit: String, known: &[String]) -> Result<Packed> {
    pack_up_to(MOST_PACKED, dir, commit, known)
}

pub fn pack_up_to(most: usize, dir: &Path, commit: String, known: &[String]) -> Result<Packed> {
    let scratch = Scratch::new()?;
    let (which, packed) = (scratch.join("which"), scratch.join("packed"));
    let known = existing(dir, known)?;
    let known = known.iter().map(|known| format!("^{known}\n"));
    fs::write(&which, format!("{commit}\n") + &known.collect::<String>())?;
    let mut git = exact();
    git.stdin(File::open(which)?).stdout(File::create(&packed)?);
    let all = ["--revs", "--thin", "--delta-base-offset", "--stdout"];
    run(git, dir, ["pack-objects", "--quiet"].into_iter().chain(all))?;
    if packed.metadata()?.len() > most as u64 {
        let why = "the commits that aren't pushed are too big to bring over";
        return Err(GitError::Git(why.to_owned()));
    }
    let mut objects = fs::read(packed)?;
    if objects.get(OBJECTS_AT..OBJECTS_AT + 4) == Some(&[0; 4]) {
        objects.clear();
    }
    Ok(Packed {
        commit,
        objects: Bytes(objects),
    })
}

pub fn unpack(
    limit: Duration,
    git: Command,
    dir: &Path,
    objects: &Bytes,
    how: &[&str],
) -> Result<()> {
    if objects.0.is_empty() {
        return Ok(());
    }
    let ask = ["index-pack", "--stdin", "--fix-thin"];
    fed(limit, git, dir, &objects.0, ask.iter().chain(how)).map(drop)
}
