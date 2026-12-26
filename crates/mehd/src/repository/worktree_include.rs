use super::{at, for_agents::is_for_agents, would_start_at};
use crate::git::{GitError, Result, git_bytes};
use std::{collections::HashSet, fs::symlink_metadata, path::Path};

const INCLUDE_FILE: &str = ".worktreeinclude";
const MAX_FILES: usize = 100_000;
const MAX_BYTES: u64 = 10 * 1024 * 1024 * 1024;

pub fn has_worktree_includes(repo: &Path, commit: &str) -> bool {
    at(repo, commit, INCLUDE_FILE).is_some_and(|list| parse_patterns(&list).next().is_some())
}

pub fn worktree_include_files(repo: &Path, commit: &str) -> Result<Vec<String>> {
    matching_ignored_files(repo, commit, |_| true)
}

pub fn agent_worktree_include_files(repo: &Path, commit: &str) -> Result<Vec<String>> {
    matching_ignored_files(repo, commit, |file| is_for_agents(file.as_bytes()))
}

pub fn agent_worktree_include_files_at_start(repo: &Path) -> Result<Vec<String>> {
    let at_start = |start: String| agent_worktree_include_files(repo, &start);
    would_start_at(repo).map_or_else(|| Ok(vec![]), at_start)
}

fn matching_ignored_files(
    repo: &Path,
    commit: &str,
    predicate: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    let list = at(repo, commit, INCLUDE_FILE).unwrap_or_default();
    let exclude = parse_patterns(&list).map(|pattern| format!("--exclude={pattern}"));
    let exclude: Vec<_> = exclude.collect();
    if exclude.is_empty() {
        return Ok(vec![]);
    }
    let untracked = |args: &[String]| {
        let base = ["ls-files", "-z", "--others"].map(str::to_owned);
        git_bytes(repo, base.iter().chain(args))
    };
    let not_ignored = untracked(&["--exclude-standard".to_owned()])?;
    let not_ignored: HashSet<_> = split_nul_paths(&not_ignored).collect();
    let matched = untracked(&[vec!["--ignored".to_owned()], exclude].concat())?;
    let matched =
        split_nul_paths(&matched).filter(|file| predicate(file) && !not_ignored.contains(file));
    let (mut result, mut bytes) = (vec![], 0);
    for file in matched {
        let Ok(meta) = symlink_metadata(repo.join(file)) else {
            continue;
        };
        if meta.is_file() {
            bytes += meta.len();
            result.push(file.to_owned());
            check_limits(result.len(), bytes)?;
        }
    }
    Ok(result)
}

fn check_limits(files: usize, bytes: u64) -> Result<()> {
    let why = match (files > MAX_FILES, bytes > MAX_BYTES) {
        (true, _) => format!("more than {MAX_FILES} files"),
        (_, true) => format!("more than {} GB", MAX_BYTES >> 30),
        _ => return Ok(()),
    };
    Err(GitError::Git(format!("{INCLUDE_FILE} matches {why}")))
}

fn parse_patterns(list: &str) -> impl Iterator<Item = &str> {
    let lines = list.lines().map(str::trim_end);
    lines.filter(|line| !line.is_empty() && !line.starts_with('#'))
}

fn split_nul_paths(output: &[u8]) -> impl Iterator<Item = &str> {
    let entries = output.split(|byte| *byte == 0);
    entries.filter_map(|file| std::str::from_utf8(file).ok().filter(|it| !it.is_empty()))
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
        assert!(!has_worktree_includes(&own, &start()));
        assert!(worktree_include_files(&own, &start()).unwrap().is_empty());

        let list = "# Keys\n\n.env*\n!.env.example  \nconfig/keys/\nnotes.txt\n*.rs\n";
        write(own.join(INCLUDE_FILE), list).unwrap();
        assert!(!has_worktree_includes(&own, &start()), "it isn't committed");
        git(&own, ["add", INCLUDE_FILE]).unwrap();
        git(&own, ["commit", "--quiet", "-m", "List"]).unwrap();
        git(&own, ["push", "--quiet", "origin", "main"]).unwrap();
        assert!(has_worktree_includes(&own, &start()));
        let files = worktree_include_files(&own, &start()).unwrap();
        assert_eq!(files, [".env", "app/.env.local", "config/keys/dev.pem"]);
        assert!(
            agent_worktree_include_files_at_start(&own)
                .unwrap()
                .is_empty()
        );
        create_dir_all(own.join("config/keys/.agents")).unwrap();
        write(own.join("config/keys/.agents/key.md"), "").unwrap();
        let for_agents = agent_worktree_include_files_at_start(&own).unwrap();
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
        assert!(check_limits(MAX_FILES, MAX_BYTES).is_ok());
        let why = check_limits(MAX_FILES + 1, 0).unwrap_err().to_string();
        assert_eq!(why, ".worktreeinclude matches more than 100000 files");
        let why = check_limits(1, MAX_BYTES + 1).unwrap_err().to_string();
        assert_eq!(why, ".worktreeinclude matches more than 10 GB");
    }
}
