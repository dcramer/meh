use super::{Result, git, git_bytes, main, run};
use crate::{git as program, harness::on_device, scratch::Scratch};
use meh_proto::profile::Harness;
use std::{
    ffi::OsString,
    fs::{File, create_dir_all, write},
    path::Path,
};

const SHARED: &str = ".agents";
const SKILL: &[u8] = b"SKILL.md";
const SUBMODULE: &[u8] = b"160000 ";

pub struct ForAgents(Vec<u8>);

fn their_folders() -> Vec<&'static [u8]> {
    let own = Harness::ALL
        .into_iter()
        .filter_map(|of| on_device(of).folder_in_a_project());
    own.chain([SHARED]).map(str::as_bytes).collect()
}

fn is_for_agents(entry: &[u8], folders: &[&[u8]]) -> bool {
    let path = entry.splitn(2, |byte| *byte == b'\t').nth(1);
    let ends = |byte: &u8| matches!(byte, b'/' | 0);
    let mut parts = path.into_iter().flat_map(|path| path.split(ends));
    !entry.starts_with(SUBMODULE) && parts.any(|part| part == SKILL || folders.contains(&part))
}

pub fn for_agents(repo: &Path) -> Result<ForAgents> {
    let own = || git(repo, ["rev-parse", "--verify", "--quiet", "HEAD"]).ok();
    let Some(start) = main(repo).or_else(own) else {
        return Ok(ForAgents(vec![]));
    };
    let all = git_bytes(repo, ["ls-tree", "-r", "-z", "--full-tree", &start])?;
    let folders = their_folders();
    let theirs = all.split_inclusive(|byte| *byte == 0);
    let theirs = theirs.filter(|entry| is_for_agents(entry, &folders));
    Ok(ForAgents(theirs.flatten().copied().collect()))
}

impl ForAgents {
    pub fn listed(&self) -> &[u8] {
        &self.0
    }

    pub fn put_in(&self, repo: &Path, folder: &Path) -> Result<()> {
        create_dir_all(folder)?;
        if self.0.is_empty() {
            return Ok(());
        }
        let scratch = Scratch::new()?;
        let list = scratch.join("list");
        write(&list, &self.0)?;
        let with_its_own_index = || {
            let mut git = program::command();
            git.env("GIT_INDEX_FILE", scratch.join("index"));
            git
        };
        let mut reads = with_its_own_index();
        reads.stdin(File::open(list)?);
        run(reads, repo, ["update-index", "-z", "--index-info"])?;
        let mut into = OsString::from("--prefix=");
        into.push(folder.join(""));
        let args = ["checkout-index".into(), "--all".into(), into];
        run(with_its_own_index(), repo, args).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::{
        clone, fetch,
        tests::{Repo, commit, give_identity},
    };
    use std::fs::read_to_string;

    fn put(repo: &Path, into: &Path) {
        for_agents(repo).unwrap().put_in(repo, into).unwrap();
    }

    #[test]
    fn an_agent_sees_the_skills_a_new_thread_would_have_not_those_of_an_old_checkout() {
        let repo = Repo::new();
        let own = repo.repo();
        git(&own, ["remote", "set-head", "origin", "main"]).unwrap();
        let theirs = repo.dir.join("theirs");
        clone(repo.dir.join("remote.git").to_str().unwrap(), &theirs, None).unwrap();
        give_identity(&theirs);
        for folder in [".agents/skills/ship", "tools/test", ".claude/commands"] {
            create_dir_all(theirs.join(folder)).unwrap();
        }
        std::os::unix::fs::symlink("../.agents/skills", theirs.join(".claude/skills")).unwrap();
        for file in [
            ".agents/skills/ship/SKILL.md",
            "tools/test/SKILL.md",
            "tools/test/big.bin",
            ".claude/commands/go.md",
        ] {
            commit(&theirs, file);
        }
        git(&theirs, ["push", "--quiet"]).unwrap();
        create_dir_all(own.join(".agents/skills/mine")).unwrap();
        write(own.join(".agents/skills/mine/SKILL.md"), "Not committed").unwrap();

        let before = repo.dir.join("before");
        put(&own, &before);
        assert!(!before.join(".claude").exists());

        fetch(&own, None).unwrap();
        let after = repo.dir.join("after");
        put(&own, &after);
        for file in [
            ".claude/skills/ship/SKILL.md",
            ".claude/commands/go.md",
            "tools/test/SKILL.md",
        ] {
            assert!(read_to_string(after.join(file)).is_ok(), "{file}");
        }
        for file in ["README.md", "tools/test/big.bin", ".agents/skills/mine"] {
            assert!(!after.join(file).exists(), "{file}");
        }
        let status = git(&own, ["status", "--porcelain"]).unwrap();
        assert_eq!(status, "?? .agents/", "it's left as it was");
    }

    #[test]
    fn a_repository_without_a_commit_has_nothing_for_agents_and_gets_none() {
        let folder = meh_testing::Folder::new();
        git(&folder, ["init", "--quiet"]).unwrap();
        put(&folder, &folder.join("out"));
        assert!(folder.join("out").is_dir());
        assert!(crate::worktree::has_no_commits(&folder));
    }
}
