use super::{at, for_agents::is_for_agents, would_start_at};
use crate::git::{GitError, Result, git_bytes};
use std::{collections::HashSet, fs::symlink_metadata, path::Path};

const LIST: &str = ".worktreeinclude";
const MOST_FILES: usize = 100_000;
const MOST_BYTES: u64 = 10 * 1024 * 1024 * 1024;

pub fn includes_any(repo: &Path, commit: &str) -> bool {
    at(repo, commit, LIST).is_some_and(|list| patterns(&list).next().is_some())
}

pub fn included(repo: &Path, commit: &str) -> Result<Vec<String>> {
    listed(repo, commit, |_| true)
}

pub fn included_for_agents(repo: &Path, commit: &str) -> Result<Vec<String>> {
    listed(repo, commit, |file| is_for_agents(file.as_bytes()))
}

pub fn included_in_a_new_one(repo: &Path) -> Result<Vec<String>> {
    let its = |start: String| included_for_agents(repo, &start);
    would_start_at(repo).map_or_else(|| Ok(vec![]), its)
}

fn listed(repo: &Path, commit: &str, is_wanted: impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let list = at(repo, commit, LIST).unwrap_or_default();
    let exclude = patterns(&list).map(|pattern| format!("--exclude={pattern}"));
    let exclude: Vec<_> = exclude.collect();
    if exclude.is_empty() {
        return Ok(vec![]);
    }
    let untracked = |which: &[String]| {
        let ask = ["ls-files", "-z", "--others"].map(str::to_owned);
        git_bytes(repo, ask.iter().chain(which))
    };
    let not_ignored = untracked(&["--exclude-standard".to_owned()])?;
    let not_ignored: HashSet<_> = files(&not_ignored).collect();
    let listed = untracked(&[vec!["--ignored".to_owned()], exclude].concat())?;
    let listed = files(&listed).filter(|file| is_wanted(file) && !not_ignored.contains(file));
    let (mut all, mut bytes) = (vec![], 0);
    for file in listed {
        let Ok(its) = symlink_metadata(repo.join(file)) else {
            continue;
        };
        if its.is_file() {
            bytes += its.len();
            all.push(file.to_owned());
            is_not_too_much(all.len(), bytes)?;
        }
    }
    Ok(all)
}

fn is_not_too_much(files: usize, bytes: u64) -> Result<()> {
    let why = match (files > MOST_FILES, bytes > MOST_BYTES) {
        (true, _) => format!("more than {MOST_FILES} files"),
        (_, true) => format!("more than {} GB", MOST_BYTES >> 30),
        _ => return Ok(()),
    };
    Err(GitError::Git(format!("{LIST} matches {why}")))
}

fn patterns(list: &str) -> impl Iterator<Item = &str> {
    let lines = list.lines().map(str::trim_end);
    lines.filter(|line| !line.is_empty() && !line.starts_with('#'))
}

fn files(said: &[u8]) -> impl Iterator<Item = &str> {
    let all = said.split(|byte| *byte == 0);
    all.filter_map(|file| std::str::from_utf8(file).ok().filter(|it| !it.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        git::git,
        repository::{
            copy,
            fixture::{Repo, commit},
            would_start_at,
        },
    };
    use std::{
        fs::{create_dir_all, read_to_string, write},
        os::unix::fs::symlink,
    };

    #[test]
    fn a_new_folder_gets_what_the_repository_lists_and_git_ignores() {
        let repo = Repo::new();
        let own = repo.repo();
        let start = || would_start_at(&own).unwrap();
        for folder in ["config/keys", "app", "build"] {
            create_dir_all(own.join(folder)).unwrap();
        }
        write(own.join(".gitignore"), ".env*\nconfig/keys/\nbuild/\n").unwrap();
        commit(&own, "app/main.rs");
        for file in [
            ".env",
            "app/.env.local",
            "app/.env.example",
            "config/keys/dev.pem",
            "build/out",
            "notes.txt",
        ] {
            write(own.join(file), file).unwrap();
        }
        symlink("/etc/hostname", own.join(".env.link")).unwrap();
        assert!(!includes_any(&own, &start()));
        assert!(included(&own, &start()).unwrap().is_empty());

        let list = "# Keys\n\n.env*\n!.env.example  \nconfig/keys/\nnotes.txt\n*.rs\n";
        write(own.join(LIST), list).unwrap();
        assert!(!includes_any(&own, &start()), "it isn't committed");
        git(&own, ["add", LIST]).unwrap();
        git(&own, ["commit", "--quiet", "-m", "List"]).unwrap();
        git(&own, ["push", "--quiet", "origin", "main"]).unwrap();
        assert!(includes_any(&own, &start()));
        let files = included(&own, &start()).unwrap();
        assert_eq!(files, [".env", "app/.env.local", "config/keys/dev.pem"]);
        assert!(included_in_a_new_one(&own).unwrap().is_empty());
        create_dir_all(own.join("config/keys/.agents")).unwrap();
        write(own.join("config/keys/.agents/key.md"), "").unwrap();
        let for_agents = included_in_a_new_one(&own).unwrap();
        assert_eq!(for_agents, ["config/keys/.agents/key.md"]);

        let tree = repo.thread("Fix it");
        write(tree.folder().join(".env"), "its own").unwrap();
        copy(&own, tree.folder(), &files).unwrap();
        let has = |file: &str| read_to_string(tree.folder().join(file)).unwrap();
        assert_eq!(has(".env"), "its own");
        assert_eq!(has("config/keys/dev.pem"), "config/keys/dev.pem");
        assert_eq!(git(tree.folder(), ["status", "--porcelain"]).unwrap(), "");
    }

    #[test]
    fn a_list_that_matches_too_much_says_so() {
        assert!(is_not_too_much(MOST_FILES, MOST_BYTES).is_ok());
        let why = is_not_too_much(MOST_FILES + 1, 0).unwrap_err().to_string();
        assert_eq!(why, ".worktreeinclude matches more than 100000 files");
        let why = is_not_too_much(1, MOST_BYTES + 1).unwrap_err().to_string();
        assert_eq!(why, ".worktreeinclude matches more than 10 GB");
    }
}
