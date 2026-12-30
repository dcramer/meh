use super::{fetch, has_commit};
use crate::{
    git::{GitError, Result, commit_at, git, git_bytes},
    git_proxy::GitProxy,
    habitat::branch_or_saved_ref,
};
use meh_daemon_common::temp_dir::TempDir;
use meh_link::{api::Commits, pairing::Bytes};
use std::{ffi::OsStr, path::Path};

const MOST_PACKED: usize = 32 * 1024 * 1024;

pub fn pack(repo: &Path, branch: &str) -> Result<Commits> {
    let own = branch_or_saved_ref(repo, branch);
    let own = own.and_then(|own| Some((commit_at(repo, &own)?, own)));
    let (commit, own) = own.ok_or_else(|| GitError::Git(format!("{branch} is gone")))?;
    let theirs = "--remotes=origin";
    let new = git(repo, ["rev-list", "--count", &own, "--not", theirs])?;
    let bundle = if new == "0" {
        vec![]
    } else {
        git_bytes(
            repo,
            ["bundle", "create", "--quiet", "-", &own, "--not", theirs],
        )?
    };
    let bundle = if bundle.len() > MOST_PACKED {
        vec![]
    } else {
        bundle
    };
    Ok(Commits {
        branch: branch.to_owned(),
        commit,
        bundle: Bytes(bundle),
    })
}

pub fn receive(
    repo: &Path,
    commits: &Commits,
    name: Option<&str>,
    git_proxy: Option<&GitProxy>,
) -> Result<()> {
    let Commits {
        branch,
        commit,
        bundle,
    } = commits;
    if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(GitError::Git("that isn't a commit".to_owned()));
    }
    let known = || has_commit(repo, commit);
    let unpack = || match bundle.0.is_empty() {
        true => Ok(()),
        false => take_in(repo, commit, &bundle.0),
    };
    if !known() && (unpack().is_err() || !known()) {
        let _ = fetch(repo, git_proxy);
        if !known() {
            unpack()?;
        }
    }
    if !known() {
        let error = format!(
            "the commits on {branch} are too big to send. Push that branch, then try again"
        );
        return Err(GitError::Git(error));
    }
    if let Some(name) = name {
        git(
            repo,
            ["update-ref", &format!("refs/remotes/{name}"), commit],
        )?;
    }
    Ok(())
}

fn take_in(repo: &Path, commit: &str, bundle: &[u8]) -> Result<()> {
    let temp_dir = TempDir::new()?;
    let file = temp_dir.join("commits.bundle");
    std::fs::write(&file, bundle)?;
    let only_that = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head"];
    let args = only_that.iter().map(OsStr::new);
    git(repo, args.chain([file.as_os_str(), commit.as_ref()])).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        habitat::{UnsavedPolicy, create_worktree as create, restore},
        repository::{
            DEVICES, clone,
            fixture::{Repo, commit, give_identity},
        },
    };

    #[test]
    fn commits_still_travel_once_their_branch_is_gone() {
        let here = Repo::new();
        let there = here.dir.join("there");
        clone(here.dir.join("remote.git").to_str().unwrap(), &there, None).unwrap();
        let tree = here.thread("Work");
        commit(tree.folder(), "work");
        let ended = git(tree.folder(), ["rev-parse", "HEAD"]).unwrap();
        assert!(here.puts_away(&tree, UnsavedPolicy::SaveAll));
        assert!(here.drops_branch(&tree, &ended));

        let sent = pack(&here.repo(), &tree.branch).unwrap();
        assert_eq!(sent.commit, ended);
        assert!(!sent.bundle.0.is_empty());
        receive(&there, &sent, None, None).unwrap();
        assert!(has_commit(&there, &ended));

        restore(&here.repo(), &tree).unwrap();
        git(tree.folder(), ["branch", "-m", "its-own"]).unwrap();
        commit(tree.folder(), "later");
        assert!(
            pack(&here.repo(), &tree.branch).is_err(),
            "never an old one"
        );
    }

    #[test]
    fn what_another_device_sends_changes_no_branch() {
        let here = Repo::new();
        let tree = here.thread("Work");
        commit(tree.folder(), "work");
        let mut sent = pack(&here.repo(), &tree.branch).unwrap();
        let own = format!("refs/heads/{}", tree.branch);
        let forced = format!("+{}:refs/heads/main", sent.commit);
        let header = sent
            .bundle
            .0
            .windows(2)
            .position(|it| it == b"\n\n")
            .unwrap();
        let named = String::from_utf8(sent.bundle.0[..header].to_vec()).unwrap();
        let named = named.replace(&own, &forced);
        sent.bundle.0.splice(..header, named.into_bytes());

        let there = here.dir.join("there");
        clone(here.dir.join("remote.git").to_str().unwrap(), &there, None).unwrap();
        let main = || commit_at(&there, "refs/heads/main").unwrap();
        let before = main();
        let _ = receive(&there, &sent, None, None);
        assert_eq!(main(), before);
    }

    #[test]
    fn commits_travel_to_another_computer_and_back() {
        let here = Repo::new();
        let there = here.dir.join("there");
        clone(here.dir.join("remote.git").to_str().unwrap(), &there, None).unwrap();
        give_identity(&there);
        let parent = here.thread("Parent");
        let nothing = pack(&here.repo(), &parent.branch).unwrap();
        assert!(nothing.bundle.0.is_empty());
        receive(&there, &nothing, None, None).unwrap();

        commit(parent.folder(), "from-parent");
        let sent = pack(&here.repo(), &parent.branch).unwrap();
        receive(&there, &sent, None, None).unwrap();
        let trees = here.dir.join("trees-there");
        let child = create(&there, &trees, "Child", &sent.commit).unwrap();
        assert!(child.folder().join("from-parent").exists());

        commit(child.folder(), "from-child");
        let name = format!("{DEVICES}/gpu-01/child");
        receive(
            &here.repo(),
            &pack(&there, &child.branch).unwrap(),
            Some(&name),
            None,
        )
        .unwrap();
        git(parent.folder(), ["merge", "--quiet", &name]).unwrap();
        assert!(parent.folder().join("from-child").exists());

        let lost = Commits {
            bundle: Bytes(vec![]),
            commit: "0123abcd".repeat(5),
            ..sent
        };
        assert!(
            receive(&there, &lost, None, None)
                .unwrap_err()
                .to_string()
                .contains("too big")
        );
        let odd = Commits {
            commit: "--upload-pack=x".into(),
            ..lost
        };
        let why = receive(&there, &odd, None, None).unwrap_err();
        assert_eq!(why.to_string(), "that isn't a commit");
    }
}
