use super::{fetch, has_commit};
use crate::{
    git::{GitError, Result, git, git_bytes},
    passage::Passage,
    scratch::Scratch,
};
use meh_link::{api::Commits, pairing::Bytes};
use std::{ffi::OsStr, path::Path};

const MOST_PACKED: usize = 32 * 1024 * 1024;

pub fn pack(repo: &Path, branch: &str) -> Result<Commits> {
    let own = format!("refs/heads/{branch}");
    let commit = git(
        repo,
        ["rev-parse", "--verify", &format!("{own}^{{commit}}")],
    )?;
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
    passage: Option<&Passage>,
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
        false => take_in(repo, branch, &bundle.0),
    };
    if !known() && (unpack().is_err() || !known()) {
        let _ = fetch(repo, passage);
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

fn take_in(repo: &Path, branch: &str, bundle: &[u8]) -> Result<()> {
    let scratch = Scratch::new()?;
    let file = scratch.join("commits.bundle");
    std::fs::write(&file, bundle)?;
    let from = format!("refs/heads/{branch}");
    let only_that = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head"];
    let args = only_that.iter().map(OsStr::new);
    git(repo, args.chain([file.as_os_str(), from.as_ref()])).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        habitat::{create, look},
        repository::{
            DEVICES, clone,
            fixture::{Repo, commit, give_identity},
        },
    };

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
        assert_eq!(
            look(&here.repo(), &parent).unwrap().unsaved.unpushed,
            2,
            "on another device isn't pushed"
        );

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
        assert!(receive(&there, &odd, None, None).is_err());
    }
}
