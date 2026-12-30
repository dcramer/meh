use super::objects::{change_refs, existing};
use crate::{
    git::{Result, exact, fed, git, is_full_id, run, without_settings},
    git_proxy::GitProxy,
    remote_git::{GIVES_UP, Read},
    repository::{fetch, one_at_a_time},
};
use meh_daemon_common::private::remove_if_there;
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const LS_REMOTE_TIMEOUT: Duration = Duration::from_secs(60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_PACK_COUNT: usize = 50;
const SAFE_UPLOAD_PACK_ARG: &str = "--upload-pack=env GIT_GRAFT_FILE=/dev/null/none \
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

pub fn store_path(stores: &Path, repository: &str) -> PathBuf {
    stores.join(format!("{}.git", repository.to_ascii_lowercase()))
}

pub fn tips(store: &Path) -> Result<Vec<String>> {
    let all: HashSet<_> = refs(store)?.into_values().collect();
    Ok(all.into_iter().collect())
}

pub fn sync_store(store: &Path, repo: &Path, git_proxy: Option<&GitProxy>) -> Result<()> {
    let store = canonicalize_store_path(store)?;
    one_at_a_time(&store, || {
        init_bare_store(&store)?;
        let mut remote_refs = ls_remote(repo, git_proxy, &["HEAD", "refs/heads/*", "refs/tags/*"])?;
        if missing_remote_branches(repo, &remote_refs)?
            && let Err(error) = fetch(repo, git_proxy)
        {
            tracing::warn!("exception.message" = %error, "couldn't fetch what a sandbox's store lacks");
        }
        if ignores_case(&store)? {
            let mut names = HashSet::new();
            remote_refs
                .refs
                .retain(|name, _| names.insert(name.to_lowercase()));
        }
        sync_objects_and_refs(&store, repo, &remote_refs)?;
        if let Err(error) = repack_if_needed(&store, MAX_PACK_COUNT) {
            tracing::warn!("exception.message" = %error, "couldn't tidy a sandbox's store");
        }
        Ok(())
    })
}

fn canonicalize_store_path(store: &Path) -> io::Result<PathBuf> {
    let above = store.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(above)?;
    Ok(above
        .canonicalize()?
        .join(store.file_name().unwrap_or_default()))
}

fn init_bare_store(store: &Path) -> Result<()> {
    if store.exists() {
        return Ok(());
    }
    let unfinished = store.with_extension("making");
    remove_if_there(&unfinished)?;
    fs::create_dir(&unfinished)?;
    let init = ["init", "--quiet", "--bare", "--template="];
    run(without_settings(), &unfinished, init)?;
    let config = unfinished.join("config");
    fs::write(&config, fs::read_to_string(&config)? + SETTINGS)?;
    Ok(fs::rename(unfinished, store)?)
}

#[derive(Default)]
pub struct RemoteRefs {
    main: Option<String>,
    pub refs: BTreeMap<String, String>,
}

pub fn ls_remote(repo: &Path, git_proxy: Option<&GitProxy>, which: &[&str]) -> Result<RemoteRefs> {
    let ask = [&GIVES_UP[..], &["ls-remote", "--symref", "origin"], which].concat();
    let look = Read {
        dir: repo,
        remote: "origin",
        clones_to: None,
        limit: Some(LS_REMOTE_TIMEOUT),
    };
    let said = look.run(&ask, git_proxy)?;
    let mut remote_refs = RemoteRefs::default();
    for line in String::from_utf8_lossy(&said).lines() {
        let Some((what, name)) = line.split_once('\t') else {
            continue;
        };
        if let Some(main) = what.strip_prefix("ref: ").filter(|_| name == "HEAD") {
            remote_refs.main = Some(main.to_owned());
        }
        let is_readable = !name.ends_with("^{}") && !name.contains(char::REPLACEMENT_CHARACTER);
        if is_full_id(what) && name.starts_with("refs/") && is_readable {
            remote_refs.refs.insert(name.to_owned(), what.to_owned());
        }
    }
    Ok(remote_refs)
}

fn refs(store: &Path) -> Result<BTreeMap<String, String>> {
    let said = git(store, ["for-each-ref", "--format=%(objectname) %(refname)"])?;
    let each = said.lines().filter_map(|line| line.split_once(' '));
    Ok(each
        .map(|(id, name)| (name.to_owned(), id.to_owned()))
        .collect())
}

fn missing_remote_branches(repo: &Path, remote_refs: &RemoteRefs) -> Result<bool> {
    let branches = remote_refs.refs.iter();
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

fn sync_objects_and_refs(store: &Path, repo: &Path, remote_refs: &RemoteRefs) -> Result<()> {
    let now = refs(store)?;
    let all: Vec<_> = remote_refs.refs.values().cloned().collect();
    let known = existing(repo, &all)?;
    let changed = remote_refs
        .refs
        .iter()
        .filter(|(name, id)| now.get(*name) != Some(*id) && known.contains(*id));
    let changed: Vec<_> = changed.collect();
    if !changed.is_empty() {
        let from = repo.canonicalize()?;
        let only_that = ["fetch", "--quiet", "--stdin", "--no-tags"].map(AsRef::as_ref);
        let nothing_else = ["--no-write-fetch-head", SAFE_UPLOAD_PACK_ARG].map(AsRef::as_ref);
        let args = only_that.into_iter().chain(nothing_else);
        let wanted: String = changed.iter().map(|(_, id)| format!("{id}\n")).collect();
        fed(
            FETCH_TIMEOUT,
            exact(),
            store,
            wanted.as_bytes(),
            args.chain([from.as_os_str()]),
        )?;
    }
    let gone = now
        .keys()
        .filter(|name| !remote_refs.refs.contains_key(*name));
    let gone: Vec<_> = gone.map(|name| format!("delete {name}\0\0")).collect();
    change_refs(store, &gone)?;
    let new = changed
        .iter()
        .map(|(name, id)| format!("update {name}\0{id}\0\0"));
    change_refs(store, &new.collect::<Vec<_>>())?;
    if let Some(main) = &remote_refs.main {
        git(store, ["symbolic-ref", "HEAD", main])?;
    }
    Ok(())
}

fn repack_if_needed(store: &Path, max_packs: usize) -> Result<()> {
    let packs = fs::read_dir(store.join("objects/pack"))?.flatten();
    let is_one = |file: &fs::DirEntry| file.path().extension().is_some_and(|it| it == "pack");
    if packs.filter(is_one).count() > max_packs {
        git(store, ["repack", "--quiet", "--geometric=2", "-d"])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
