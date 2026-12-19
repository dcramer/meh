use super::{GitError, Result, Worktree, git, git_bytes, is_dirty};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

const LINK: &str = "160000";
const HOLDS_CHANGES: [&str; 3] = ["rebase-merge", "rebase-apply", "MERGE_AUTOSTASH"];

struct Entry {
    is_hidden: bool,
    is_link: bool,
    content: String,
    path: PathBuf,
}

pub fn are_in(tree: &Worktree) -> Result<bool> {
    let is_filled = |entry: &Entry| {
        let own = tree.path.join(&entry.path).join(".git");
        Ok(entry.is_link && exists(&own)?)
    };
    let modules = folder_of(&tree.path)?.join("modules");
    Ok(!is_empty(&modules)? || any(&links_and_hidden(&tree.path)?, is_filled)?)
}

pub fn have_work(tree: &Worktree) -> Result<bool> {
    let own = folder_of(&tree.path)?;
    let modules = own.join("modules");
    let (all, index) = (repositories(&modules)?, links_and_hidden(&tree.path)?);
    if all.is_empty() && !index.iter().any(|entry| entry.is_link) {
        return Ok(false);
    }
    let came = linked_at(&own, std::slice::from_ref(&tree.base))?;
    let has_history = |module: &PathBuf| has_own_history(module, &came);
    Ok(any(&all, has_history)? || has_files(&tree.path, &index, &modules, &came)?)
}

pub fn folder_of(top: &Path) -> Result<PathBuf> {
    let said = git_bytes(top, ["rev-parse", "--show-cdup", "--absolute-git-dir"])?;
    let Some(path) = said.strip_prefix(b"\n") else {
        let why = format!("{} isn't a repository of its own", top.display());
        return Err(GitError::Git(why));
    };
    let path = path.strip_suffix(b"\n").unwrap_or(path);
    Ok(PathBuf::from(OsStr::from_bytes(path)))
}

fn has_files(folder: &Path, index: &[Entry], modules: &Path, came: &[String]) -> Result<bool> {
    any(index, |entry| {
        if !entry.is_link {
            return Ok(false);
        }
        let submodule = folder.join(&entry.path);
        if is_behind_a_link(folder, &entry.path) {
            return Ok(true);
        }
        if !exists(&submodule.join(".git"))? {
            return Ok(!is_empty(&submodule)?);
        }
        let own = folder_of(&submodule)?;
        if !own.starts_with(modules) && has_own_history(&own, came)? {
            return Ok(true);
        }
        let inside = links_and_hidden(&submodule)?;
        let has_more = inside.iter().any(|entry| entry.is_link);
        let has_more = has_more && {
            let came = linked_at(&own, came)?;
            has_files(&submodule, &inside, modules, &came)?
        };
        Ok(has_more || hides_a_change(&submodule, &inside)? || is_dirty(&submodule)?)
    })
}

fn is_behind_a_link(folder: &Path, path: &Path) -> bool {
    let mut above = path.ancestors().filter(|at| !at.as_os_str().is_empty());
    above.any(|at| folder.join(at).is_symlink())
}

fn hides_a_change(folder: &Path, index: &[Entry]) -> Result<bool> {
    any(index, |entry| {
        if !entry.is_hidden || entry.is_link || !exists(&folder.join(&entry.path))? {
            return Ok(false);
        }
        let ask = [
            "hash-object".as_ref(),
            "--".as_ref(),
            entry.path.as_os_str(),
        ];
        Ok(git(folder, ask)? != entry.content)
    })
}

pub fn holds_changes(repository: &Path) -> Result<bool> {
    any(&HOLDS_CHANGES, |name| Ok(exists(&repository.join(name))?))
}

fn has_own_history(repository: &Path, came: &[String]) -> Result<bool> {
    if !is_empty(&repository.join("worktrees"))? || holds_changes(repository)? {
        return Ok(true);
    }
    let ask = [
        "rev-list",
        "--max-count=1",
        "--ignore-missing",
        "--exclude=refs/tags/*",
        "--all",
        "--reflog",
        "--not",
        "--remotes",
    ];
    let ask = ask.into_iter().chain(came.iter().map(String::as_str));
    if !ask_in(repository, ask)?.is_empty() {
        return Ok(true);
    }
    let inside = repositories(&repository.join("modules"))?;
    if inside.is_empty() {
        return Ok(false);
    }
    let came = linked_at(repository, came)?;
    any(&inside, |module| has_own_history(module, &came))
}

fn linked_at(repository: &Path, commits: &[String]) -> Result<Vec<String>> {
    if commits.is_empty() {
        return Ok(vec![]);
    }
    let here = ["rev-list", "--no-walk", "--ignore-missing"].into_iter();
    let here = here.chain(commits.iter().map(String::as_str));
    let mut linked = vec![];
    for commit in ask_in(repository, here)?.lines() {
        let files = ask_in(repository, ["ls-tree", "-r", "-z", commit])?;
        let entries = files.split('\0').map(|entry| entry.split([' ', '\t']));
        linked.extend(entries.filter_map(|mut entry| {
            let is_link = entry.next() == Some(LINK);
            entry.nth(1).filter(|_| is_link).map(str::to_owned)
        }));
    }
    Ok(linked)
}

fn links_and_hidden(folder: &Path) -> Result<Vec<Entry>> {
    let said = git_bytes(folder, ["ls-files", "--stage", "-v", "-z"])?;
    let entries = said.split(|byte| *byte == 0).filter_map(|entry| {
        let at = entry.iter().position(|byte| *byte == b'\t')?;
        let about = std::str::from_utf8(&entry[..at]).ok()?;
        let mut about = about.split(' ');
        let (tag, mode, content) = (about.next()?, about.next()?, about.next()?);
        let is_hidden = tag == "S" || tag.starts_with(|c: char| c.is_ascii_lowercase());
        let is_link = mode == LINK;
        (is_hidden || is_link).then(|| Entry {
            is_hidden,
            is_link,
            content: content.to_owned(),
            path: PathBuf::from(OsStr::from_bytes(&entry[at + 1..])),
        })
    });
    Ok(entries.collect())
}

fn ask_in<'a>(repository: &Path, args: impl IntoIterator<Item = &'a str>) -> Result<String> {
    let mut which = OsString::from("--git-dir=");
    which.push(repository);
    let which = [which, OsString::from("--work-tree=/")];
    let args = args.into_iter().map(OsString::from);
    git(Path::new("/"), which.into_iter().chain(args))
}

fn repositories(modules: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![];
    let mut folders = vec![modules.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in entries(&folder)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let is_one = exists(&entry.path().join("HEAD"))?;
            let to = if is_one { &mut found } else { &mut folders };
            to.push(entry.path());
        }
    }
    Ok(found)
}

fn entries(folder: &Path) -> Result<Vec<io::Result<fs::DirEntry>>> {
    match fs::read_dir(folder) {
        Ok(entries) => Ok(entries.collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(error) => Err(error.into()),
    }
}

fn is_empty(folder: &Path) -> Result<bool> {
    Ok(entries(folder)?.is_empty())
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn any<T>(all: &[T], is: impl Fn(&T) -> Result<bool>) -> Result<bool> {
    for one in all {
        if is(one)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
