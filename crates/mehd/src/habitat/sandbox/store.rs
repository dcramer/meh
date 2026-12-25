use super::objects::{change_refs, exact, existing, fed, is_full_id, without_settings};
use crate::{
    git::{Result, git, git_within, run},
    git_proxy::GitProxy,
    repository::{fetch, one_at_a_time},
};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const GIVES_UP: [&str; 4] = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=10"];
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const COPIED_WITHIN: Duration = Duration::from_secs(30 * 60);
const MOST_PACKS: usize = 50;
const SERVES_ANY_COMMIT_AS_IT_IS: &str = "--upload-pack=env GIT_GRAFT_FILE=/dev/null/none \
     GIT_NO_REPLACE_OBJECTS=1 GIT_NO_LAZY_FETCH=1 \
     git -c uploadpack.allowAnySHA1InWant=true upload-pack";
const SETTINGS: &str = "
[core]
\thooksPath = /dev/null
[fetch]
\tunpackLimit = 1
[gc]
\tauto = 0
[maintenance]
\tauto = false
";

pub fn store_of(stores: &Path, repository: &str) -> PathBuf {
    stores.join(format!("{}.git", repository.to_ascii_lowercase()))
}

pub fn tips(store: &Path) -> Result<Vec<String>> {
    let all: HashSet<_> = refs(store)?.into_values().collect();
    Ok(all.into_iter().collect())
}

pub fn bring_up_to_date(store: &Path, repo: &Path, git_proxy: Option<&GitProxy>) -> Result<()> {
    let store = really(store)?;
    one_at_a_time(&store, || {
        make(&store)?;
        let mut there = ask_the_remote(repo, git_proxy, &["HEAD", "refs/heads/*", "refs/tags/*"])?;
        if lacks_a_branch(repo, &there)?
            && let Err(error) = fetch(repo, git_proxy)
        {
            tracing::warn!("exception.message" = %error, "couldn't fetch what a sandbox's store lacks");
        }
        if ignores_case(&store)? {
            let mut names = HashSet::new();
            there
                .refs
                .retain(|name, _| names.insert(name.to_lowercase()));
        }
        copy(&store, repo, &there)?;
        if let Err(error) = tidy(&store, MOST_PACKS) {
            tracing::warn!("exception.message" = %error, "couldn't tidy a sandbox's store");
        }
        Ok(())
    })
}

fn really(store: &Path) -> io::Result<PathBuf> {
    let above = store.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(above)?;
    Ok(above
        .canonicalize()?
        .join(store.file_name().unwrap_or_default()))
}

fn make(store: &Path) -> Result<()> {
    if store.exists() {
        return Ok(());
    }
    let unfinished = store.with_extension("making");
    match fs::remove_dir_all(&unfinished) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => fs::create_dir(&unfinished)?,
    }
    let init = ["init", "--quiet", "--bare", "--template="];
    run(without_settings(), &unfinished, init)?;
    let config = unfinished.join("config");
    fs::write(&config, fs::read_to_string(&config)? + SETTINGS)?;
    Ok(fs::rename(unfinished, store)?)
}

#[derive(Default)]
pub struct There {
    main: Option<String>,
    pub refs: BTreeMap<String, String>,
}

pub fn ask_the_remote(repo: &Path, git_proxy: Option<&GitProxy>, which: &[&str]) -> Result<There> {
    let ask = GIVES_UP
        .into_iter()
        .chain(["ls-remote", "--symref", "origin"]);
    let ask = ask.chain(which.iter().copied());
    let said = git_within(ANSWERS_WITHIN, repo, ask, git_proxy)?;
    let mut there = There::default();
    for line in String::from_utf8_lossy(&said).lines() {
        let Some((what, name)) = line.split_once('\t') else {
            continue;
        };
        if let Some(main) = what.strip_prefix("ref: ").filter(|_| name == "HEAD") {
            there.main = Some(main.to_owned());
        }
        let is_readable = !name.ends_with("^{}") && !name.contains(char::REPLACEMENT_CHARACTER);
        if is_full_id(what) && name.starts_with("refs/") && is_readable {
            there.refs.insert(name.to_owned(), what.to_owned());
        }
    }
    Ok(there)
}

fn refs(store: &Path) -> Result<BTreeMap<String, String>> {
    let said = git(store, ["for-each-ref", "--format=%(objectname) %(refname)"])?;
    let each = said.lines().filter_map(|line| line.split_once(' '));
    Ok(each
        .map(|(id, name)| (name.to_owned(), id.to_owned()))
        .collect())
}

fn lacks_a_branch(repo: &Path, there: &There) -> Result<bool> {
    let branches = there.refs.iter();
    let branches = branches.filter(|(name, _)| name.starts_with("refs/heads/"));
    let all: Vec<_> = branches.map(|(_, id)| id.clone()).collect();
    let known = existing(repo, &all)?;
    Ok(all.iter().any(|id| !known.contains(id)))
}

fn ignores_case(store: &Path) -> Result<bool> {
    let ask = [
        "config",
        "--type=bool",
        "--default=false",
        "core.ignoreCase",
    ];
    Ok(git(store, ask)? == "true")
}

fn copy(store: &Path, repo: &Path, there: &There) -> Result<()> {
    let now = refs(store)?;
    let all: Vec<_> = there.refs.values().cloned().collect();
    let known = existing(repo, &all)?;
    let changed = there
        .refs
        .iter()
        .filter(|(name, id)| now.get(*name) != Some(*id) && known.contains(*id));
    let changed: Vec<_> = changed.collect();
    if !changed.is_empty() {
        let from = repo.canonicalize()?;
        let only_that = ["fetch", "--quiet", "--stdin", "--no-tags"].map(AsRef::as_ref);
        let nothing_else = ["--no-write-fetch-head", SERVES_ANY_COMMIT_AS_IT_IS].map(AsRef::as_ref);
        let args = only_that.into_iter().chain(nothing_else);
        let wanted: String = changed.iter().map(|(_, id)| format!("{id}\n")).collect();
        fed(
            COPIED_WITHIN,
            exact(),
            store,
            wanted.as_bytes(),
            args.chain([from.as_os_str()]),
        )?;
    }
    let gone = now.keys().filter(|name| !there.refs.contains_key(*name));
    let gone: Vec<_> = gone.map(|name| format!("delete {name}\0\0")).collect();
    change_refs(exact(), store, &gone)?;
    let new = changed
        .iter()
        .map(|(name, id)| format!("update {name}\0{id}\0\0"));
    change_refs(exact(), store, &new.collect::<Vec<_>>())?;
    if let Some(main) = &there.main {
        git(store, ["symbolic-ref", "HEAD", main])?;
    }
    Ok(())
}

fn tidy(store: &Path, most: usize) -> Result<()> {
    let packs = fs::read_dir(store.join("objects/pack"))?.flatten();
    let is_one = |file: &fs::DirEntry| file.path().extension().is_some_and(|it| it == "pack");
    if packs.filter(is_one).count() > most {
        git(store, ["repack", "--quiet", "--geometric=2", "-d"])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
