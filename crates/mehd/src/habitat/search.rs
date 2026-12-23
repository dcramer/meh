use crate::{git::git_within, words::say};
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::Path,
    time::{Duration, Instant},
};

const MOST_FOUND: usize = 50;
const MOST_LOOKED_THROUGH: usize = 200_000;
const LISTS_WITHIN: Duration = Duration::from_secs(10);

pub(super) fn in_worktree(root: &Path, words: &str) -> Result<Vec<String>, String> {
    let words = Words::of(words);
    if words.0.is_empty() {
        return Ok(vec![]);
    }
    let ask = [
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    let said = git_within(LISTS_WITHIN, root, ask, None).map_err(say)?;
    let all = said.split(|byte| *byte == 0).take(MOST_LOOKED_THROUGH);
    let all = all.filter_map(|path| str::from_utf8(path).ok());
    Ok(best(root, all, &words))
}

pub(super) fn in_folder(root: &Path, words: &str) -> Vec<String> {
    let words = Words::of(words);
    if words.0.is_empty() {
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

struct Words(Vec<String>);

impl Words {
    fn of(typed: &str) -> Self {
        let words = typed.split_whitespace().map(str::to_lowercase);
        Self(words.collect())
    }

    fn fit(&self, path: &str) -> Option<(u8, usize, usize)> {
        let path = path.to_lowercase();
        if !self.0.iter().all(|word| path.contains(word)) {
            return None;
        }
        let last = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
        let (name, word) = (last(&path), last(self.0.last()?));
        let how = match name.find(&word) {
            Some(0) => 0,
            Some(_) => 1,
            None => 2,
        };
        Some((how, name.len(), path.len()))
    }
}

fn best<'a>(root: &Path, all: impl Iterator<Item = &'a str>, words: &Words) -> Vec<String> {
    let fit = all.filter_map(|path| Some((words.fit(path)?, path)));
    let fit: BTreeSet<_> = fit.collect();
    let there = fit.into_iter().map(|(_, path)| path);
    let there = there.filter(|path| root.join(path).is_file());
    there.take(MOST_FOUND).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git;

    fn holds(files: &[&str]) -> meh_testing::Folder {
        let folder = meh_testing::Folder::new();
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
        let files: Vec<_> = (0..MOST_FOUND + 5).map(|n| format!("{n}.rs")).collect();
        let files: Vec<_> = files.iter().map(String::as_str).collect();
        let folder = holds(&files);
        assert_eq!(in_folder(&folder, "rs").len(), MOST_FOUND);
        let away = holds(&["secret.txt"]);
        std::os::unix::fs::symlink(&*away, folder.join("link")).unwrap();
        assert_eq!(in_folder(&folder, "secret"), [""; 0]);
    }
}
