use crate::{
    git::{self as program, Result, git},
    scratch::Scratch,
};
use meh_link::{
    api::{LooseFile, LooseFiles},
    build::hex,
};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

const LOOK_LIMIT: Duration = Duration::from_secs(20);
const MOST_FILES: usize = 10_000;
const MOST_WORTH_A_LOOK: usize = 20;
const BIG: u64 = 10_000_000;

#[derive(Debug, PartialEq)]
pub enum FoundInFolder {
    Empty,
    Files(LooseFiles),
    HasRepositories,
}

fn has_child_repository(folder: &Path) -> bool {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let path = entry.path();
            path.is_dir() && path.join(".git").symlink_metadata().is_ok()
        })
}

pub fn init(folder: &Path) -> Result<()> {
    let is_chosen = git(folder, ["config", "--get", "init.defaultBranch"]).is_ok();
    let branch: &[&str] = match is_chosen {
        true => &[],
        false => &["-c", "init.defaultBranch=main"],
    };
    git(folder, branch.iter().chain(&["init", "--quiet"])).map(drop)
}

pub fn has_no_commits(repo: &Path) -> bool {
    let has_a_head = git(repo, ["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    let refs = git(repo, ["for-each-ref", "--count=1"]);
    !has_a_head && refs.is_ok_and(|refs| refs.is_empty())
}

pub fn make_the_first_commit(repo: &Path, with_files: bool) -> Result<()> {
    if !has_no_commits(repo) {
        return Ok(());
    }
    let files = match with_files {
        true => {
            git(repo, ["add", "--all"])?;
            git(repo, ["write-tree"])?
        }
        false => git(repo, ["mktree"])?,
    };
    let is_known = |who| git(repo, ["var", who]).is_ok();
    let author: &[&str] = match ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"].map(is_known) {
        [true, true] => &[],
        _ => &["-c", "user.name=meh", "-c", "user.email=meh@localhost"],
    };
    let commit = ["commit-tree", &files, "-m", "First commit"];
    let commit = git(repo, author.iter().chain(&commit))?;
    git(repo, ["update-ref", "HEAD", &commit, ""]).map(drop)
}

fn empty_repository() -> Result<Scratch> {
    let scratch = Scratch::new()?;
    git(&scratch, ["init", "--quiet"])?;
    Ok(scratch)
}

pub async fn loose_files(
    folder: &Path,
    is_a_repository: bool,
) -> std::result::Result<FoundInFolder, String> {
    let unreadable = |error: &dyn std::fmt::Display| error.to_string();
    if !is_a_repository {
        let at = folder.to_owned();
        if meh_telemetry::blocking(move || has_child_repository(&at))
            .await
            .map_err(|error| unreadable(&error))?
        {
            return Ok(FoundInFolder::HasRepositories);
        }
    }
    let scratch = move || (!is_a_repository).then(empty_repository).transpose();
    let scratch = meh_telemetry::blocking(scratch).await;
    let scratch = scratch.map_err(|error| unreadable(&error))?;
    let scratch = scratch.map_err(|error| unreadable(&error))?;
    let mut git = program::command();
    git.arg("-C").arg(folder);
    if let Some(at) = &scratch {
        git.arg("--git-dir").arg(at.join(".git"));
        git.arg("--work-tree").arg(folder);
    }
    git.args([
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ]);
    git.env("LC_ALL", "C").env("GIT_OPTIONAL_LOCKS", "0");
    let mut git = tokio::process::Command::from(git);
    let listed = tokio::time::timeout(LOOK_LIMIT, git.kill_on_drop(true).output()).await;
    let Ok(listed) = listed else {
        return Ok(FoundInFolder::Files(too_many(0, 0)));
    };
    let listed = listed.map_err(|error| unreadable(&error))?;
    if !listed.status.success() {
        return Err(unreadable(&String::from_utf8_lossy(&listed.stderr).trim()));
    }
    let folder = folder.to_owned();
    let counted = meh_telemetry::blocking(move || count(&folder, &listed.stdout)).await;
    counted.map_err(|error| unreadable(&error))
}

fn too_many(count: usize, bytes: u64) -> LooseFiles {
    LooseFiles {
        count,
        bytes,
        worth_a_look: vec![],
        mark: None,
    }
}

fn count(folder: &Path, listed: &[u8]) -> FoundInFolder {
    let names = listed.split(|byte| *byte == 0);
    let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
    if names.iter().any(|name| name.ends_with(b"/")) {
        return FoundInFolder::HasRepositories;
    }
    if names.is_empty() {
        return FoundInFolder::Empty;
    }
    if names.len() > MOST_FILES {
        return FoundInFolder::Files(too_many(names.len(), 0));
    }
    let mut mark = Sha256::new();
    let mut all = LooseFiles {
        count: names.len(),
        ..too_many(0, 0)
    };
    for name in names {
        let path = String::from_utf8_lossy(name).into_owned();
        let is = std::fs::symlink_metadata(folder.join(&path)).ok();
        let bytes = is.as_ref().map_or(0, std::fs::Metadata::len);
        let changed = is.and_then(|is| is.modified().ok()?.duration_since(UNIX_EPOCH).ok());
        let changed = changed.map_or(0, |since| since.as_nanos());
        mark.update(name);
        mark.update(format!("\0{bytes}\0{changed}\0"));
        all.bytes += bytes;
        if bytes > BIG || may_be_secret(&path) {
            all.worth_a_look.push(LooseFile { path, bytes });
        }
    }
    all.worth_a_look.truncate(MOST_WORTH_A_LOOK);
    all.mark = Some(hex(mark));
    FoundInFolder::Files(all)
}

fn may_be_secret(path: &str) -> bool {
    const NAMES: [&str; 9] = [
        ".env",
        ".envrc",
        ".git-credentials",
        ".htpasswd",
        ".netrc",
        ".npmrc",
        ".pgpass",
        ".pypirc",
        "credentials",
    ];
    const ENDINGS: [&str; 8] = [
        ".jks",
        ".kdbx",
        ".key",
        ".keystore",
        ".p12",
        ".pem",
        ".pfx",
        ".tfstate",
    ];
    const STARTS: [&str; 5] = [".env.", "credentials.", "id_", "secret.", "secrets."];
    const HARMLESS: [&str; 4] = [".example", ".pub", ".sample", ".template"];
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let has = |endings: &[&str]| endings.iter().any(|ending| name.ends_with(ending));
    let is_one = NAMES.contains(&&*name)
        || has(&ENDINGS)
        || STARTS.iter().any(|start| name.starts_with(start));
    is_one && !has(&HARMLESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::start_point;
    use std::fs;

    struct Folder(meh_testing::Folder);

    impl Folder {
        fn new() -> Self {
            Self(meh_testing::Folder::new())
        }

        fn has(&self, files: &[(&str, &str)]) {
            for (name, text) in files {
                let file = self.0.join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            }
        }

        fn git(&self, args: &str) -> String {
            git(&self.0, args.split(' ')).unwrap()
        }

        fn committed(&self) -> Vec<String> {
            let all = self.git("ls-tree -r --name-only HEAD");
            all.lines().map(str::to_owned).collect()
        }
    }

    #[test]
    fn a_first_commit_takes_in_files_only_when_asked_and_is_made_once() {
        for (with_files, committed) in [(false, vec![]), (true, vec!["notes.txt"])] {
            let folder = Folder::new();
            folder.has(&[("notes.txt", "one")]);
            init(&folder.0).unwrap();
            assert!(has_no_commits(&folder.0));
            make_the_first_commit(&folder.0, with_files).unwrap();
            assert!(!has_no_commits(&folder.0));
            assert_eq!(folder.committed(), committed);
            let first = folder.git("rev-parse HEAD");
            make_the_first_commit(&folder.0, true).unwrap();
            assert_eq!(folder.git("rev-parse HEAD"), first);
            let text = fs::read_to_string(folder.0.join("notes.txt")).unwrap();
            assert_eq!(text, "one");
        }
    }

    #[test]
    fn a_thread_can_start_in_a_repository_without_a_commit() {
        let folder = Folder::new();
        folder.git("init --quiet");
        folder.has(&[("staged.txt", "one")]);
        folder.git("add staged.txt");
        let start = start_point(&folder.0, None).unwrap();
        assert_eq!(start, folder.git("rev-parse HEAD"));
        assert_eq!(folder.committed(), [""; 0]);
        let status = folder.git("status --porcelain");
        assert_eq!(status, "A  staged.txt", "what was staged still is");
    }

    #[test]
    fn a_repository_whose_remote_cant_be_asked_gets_no_first_commit() {
        let folder = Folder::new();
        folder.git("init --quiet");
        folder.git("remote add origin /nowhere/at/all");
        assert!(start_point(&folder.0, None).is_err());
        assert!(has_no_commits(&folder.0));
        let empty = Folder::new();
        empty.git("init --quiet --bare");
        let remote = empty.0.display();
        folder.git(&format!("remote set-url origin {remote}"));
        assert!(start_point(&folder.0, None).is_ok(), "it's empty too");
    }

    #[tokio::test]
    async fn what_a_commit_would_take_in_is_listed_without_touching_the_folder() {
        let folder = Folder::new();
        assert_eq!(
            loose_files(&folder.0, false).await.unwrap(),
            FoundInFolder::Empty
        );
        folder.has(&[
            (".gitignore", "*.log\n"),
            (".env", "KEY=1"),
            (".env.example", "KEY="),
            ("deep/id_ed25519", "key"),
            ("deep/id_ed25519.pub", "key"),
            ("run.log", "x"),
        ]);
        let look = async || match loose_files(&folder.0, false).await.unwrap() {
            FoundInFolder::Files(files) => files,
            other => panic!("{other:?}"),
        };
        let files = look().await;
        assert!(!folder.0.join(".git").exists());
        assert_eq!((files.count, files.bytes), (5, 6 + 5 + 4 + 3 + 3));
        let worth: Vec<_> = files.worth_a_look.iter().map(|it| &*it.path).collect();
        assert_eq!(worth, [".env", "deep/id_ed25519"]);
        assert_eq!(look().await.mark, files.mark);
        folder.has(&[("more.txt", "")]);
        assert_ne!(look().await.mark, files.mark);
    }

    #[tokio::test]
    async fn a_folder_of_repositories_is_recognized_as_such() {
        for nested in ["api", "org/api"] {
            let folder = Folder::new();
            folder.has(&[("readme", "x"), (&format!("{nested}/main.rs"), "x")]);
            git(&folder.0.join(nested), ["init", "--quiet"]).unwrap();
            assert_eq!(
                loose_files(&folder.0, false).await.unwrap(),
                FoundInFolder::HasRepositories,
                "{nested}"
            );
            assert!(!folder.0.join(".git").exists());
        }
    }
}
