use crate::git::git_within;
use meh_daemon_common::formatting::error_string;
use meh_proto::folder::PathQuery;
use std::{
    collections::VecDeque,
    fs,
    path::Path,
    time::{Duration, Instant},
};

const MOST_LOOKED_THROUGH: usize = 200_000;
const LISTS_WITHIN: Duration = Duration::from_secs(10);

pub(super) fn in_worktree(root: &Path, words: &str) -> Result<Vec<String>, String> {
    let words = PathQuery::of(words);
    if words.is_empty() {
        return Ok(vec![]);
    }
    let ask = [
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    let said = git_within(LISTS_WITHIN, root, ask).map_err(error_string)?;
    let all = said.split(|byte| *byte == 0).take(MOST_LOOKED_THROUGH);
    let all = all.filter_map(|path| str::from_utf8(path).ok());
    Ok(best(root, all, &words))
}

pub(super) fn in_folder(root: &Path, words: &str) -> Vec<String> {
    let words = PathQuery::of(words);
    if words.is_empty() {
        return vec![];
    }
    let all = files_in(root, Instant::now() + LISTS_WITHIN);
    best(root, all.iter().map(String::as_str), &words)
}

fn files_in(root: &Path, until: Instant) -> Vec<String> {
    let mut folders = VecDeque::from([String::new()]);
    let (mut files, mut left) = (vec![], MOST_LOOKED_THROUGH);
    while let Some(folder) = folders.pop_front() {
        let Ok(all) = fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in all.flatten() {
            if left == 0 || Instant::now() > until {
                return files;
            }
            left -= 1;
            let name = entry.file_name();
            let (Some(name), Ok(kind)) = (name.to_str(), entry.file_type()) else {
                continue;
            };
            let path = match folder.as_str() {
                "" => name.to_owned(),
                folder => format!("{folder}/{name}"),
            };
            match kind.is_dir() {
                true if name == ".git" => {}
                true => folders.push_back(path),
                false => files.push(path),
            }
        }
    }
    files
}

fn best<'a>(root: &Path, all: impl Iterator<Item = &'a str>, words: &PathQuery) -> Vec<String> {
    words.best(all, |path| root.join(path).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git;

    fn holds(files: &[&str]) -> meh_testing::TestDir {
        let folder = meh_testing::TestDir::new();
        for file in files {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        folder
    }

    #[test]
    fn a_folder_without_git_is_looked_through_for_so_long() {
        let folder = holds(&["a/b.rs"]);
        assert_eq!(files_in(&folder, Instant::now() + LISTS_WITHIN), ["a/b.rs"]);
        assert_eq!(files_in(&folder, Instant::now()), [""; 0]);
    }

    #[test]
    fn a_name_comes_before_a_folder_and_the_start_of_it_before_the_rest() {
        let folder = holds(&[
            "panel/other.rs",
            "src/side_panel.rs",
            "android/PanelContent.kt",
            "src/panel.rs",
            "readme.md",
        ]);
        let found = |typed: &str| in_folder(&folder, typed);
        let all = [
            "src/panel.rs",
            "android/PanelContent.kt",
            "src/side_panel.rs",
            "panel/other.rs",
        ];
        assert_eq!(found("panel"), all);
        assert_eq!(found("  PANELCON "), ["android/PanelContent.kt"]);
        assert_eq!(found("src panel"), ["src/panel.rs", "src/side_panel.rs"]);
        assert_eq!(found("src/pan"), ["src/panel.rs"]);
        for typed in ["", "  ", "gone", "panel gone"] {
            assert_eq!(found(typed), [""; 0], "{typed}");
        }
    }

    #[test]
    fn what_git_ignores_and_whats_deleted_isnt_found_and_whats_new_is() {
        let folder = holds(&[
            ".gitignore",
            "a/known.rs",
            "a/deleted.rs",
            "target/built.rs",
            ".git/not.rs",
        ]);
        fs::write(folder.join(".gitignore"), "target\n").unwrap();
        git(&folder, ["init", "-q"]).unwrap();
        git(&folder, ["add", "."]).unwrap();
        fs::remove_file(folder.join("a/deleted.rs")).unwrap();
        fs::write(folder.join("a/néw.rs"), "").unwrap();
        let found = in_worktree(&folder, ".rs").unwrap();
        assert_eq!(found, ["a/néw.rs", "a/known.rs"]);
        assert_eq!(in_worktree(&folder, " "), Ok(vec![]));
        let in_folder = in_folder(&folder, ".rs");
        assert!(in_folder.iter().all(|path| !path.starts_with(".git/")));
        assert_eq!(in_folder.len(), 3);
    }

    #[test]
    fn it_finds_no_more_than_it_can_show_and_never_leaves_the_folder() {
        let files: Vec<_> = (0..PathQuery::MOST_FOUND + 5)
            .map(|n| format!("{n}.rs"))
            .collect();
        let files: Vec<_> = files.iter().map(String::as_str).collect();
        let folder = holds(&files);
        assert_eq!(in_folder(&folder, "rs").len(), PathQuery::MOST_FOUND);
        let away = holds(&["secret.txt"]);
        std::os::unix::fs::symlink(&*away, folder.join("link")).unwrap();
        assert_eq!(in_folder(&folder, "secret"), [""; 0]);
    }
}
