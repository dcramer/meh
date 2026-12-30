use crate::git::{GitError, Result, exact, fed, is_full_id, run};
use meh_daemon_common::temp_dir::TempDir;
use meh_link::pairing::Bytes;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    path::Path,
    process::Command,
    time::Duration,
};

pub const MAX_PACK_BYTES: usize = 40 * 1024 * 1024;
const PACK_OBJECT_COUNT_OFFSET: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Packed {
    pub commit: String,
    pub objects: Bytes,
}

const GIT_TIMEOUT: Duration = Duration::from_secs(60);

pub fn existing(dir: &Path, objects: &[String]) -> Result<HashSet<String>> {
    let ask = ["cat-file", "--batch-check=%(objectname)"];
    let said = fed(
        GIT_TIMEOUT,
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

pub fn change_refs(dir: &Path, changes: &[String]) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let ask = ["update-ref", "-m", "meh", "--stdin", "-z"];
    let changes = changes.concat();
    fed(GIT_TIMEOUT, exact(), dir, changes.as_bytes(), ask).map(drop)
}

pub fn pack(dir: &Path, commit: String, known: &[String]) -> Result<Packed> {
    pack_up_to(MAX_PACK_BYTES, dir, commit, known)
}

pub fn pack_up_to(
    max_bytes: usize,
    dir: &Path,
    commit: String,
    known: &[String],
) -> Result<Packed> {
    let temp_dir = TempDir::new()?;
    let (which, packed) = (temp_dir.join("which"), temp_dir.join("packed"));
    let known = existing(dir, known)?;
    let known = known.iter().map(|known| format!("^{known}\n"));
    fs::write(&which, format!("{commit}\n") + &known.collect::<String>())?;
    let mut git = exact();
    git.stdin(File::open(which)?).stdout(File::create(&packed)?);
    let all = ["--revs", "--thin", "--delta-base-offset", "--stdout"];
    run(git, dir, ["pack-objects", "--quiet"].into_iter().chain(all))?;
    if packed.metadata()?.len() > max_bytes as u64 {
        let why = "the commits that aren't pushed are too big to bring over";
        return Err(GitError::Git(why.to_owned()));
    }
    let mut objects = fs::read(packed)?;
    if objects.get(PACK_OBJECT_COUNT_OFFSET..PACK_OBJECT_COUNT_OFFSET + 4) == Some(&[0; 4]) {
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
