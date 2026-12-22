use super::{SKILL, copy};
use crate::{
    git::{self as program, Result, git_bytes, run},
    harness::on_device,
    scratch::Scratch,
};
use meh_proto::profile::Harness;
use std::{
    ffi::OsString,
    fs::{File, create_dir_all, read, write},
    path::{Path, PathBuf},
};

const SHARED: &str = ".agents";
const SHARED_INSTRUCTIONS: &str = "AGENTS.md";
const LINK: &[u8] = b"120000";
const SUBMODULE: &[u8] = b"160000";
const RUNS_NOTHING_OF_THE_REPOSITORYS: [&str; 6] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.splitIndex=false",
];

#[derive(Default)]
pub struct ForAgents {
    repo: PathBuf,
    listed: Vec<u8>,
    copied: Vec<String>,
}

struct Entry<'a> {
    whole: &'a [u8],
    mode: &'a [u8],
    blob: &'a [u8],
    path: &'a [u8],
}

impl<'a> Entry<'a> {
    fn all(listed: &'a [u8]) -> impl Iterator<Item = Self> {
        let entries = listed.split_inclusive(|byte| *byte == 0);
        entries.filter_map(|whole| {
            let entry = whole.strip_suffix(b"\0")?;
            let tab = entry.iter().position(|byte| *byte == b'\t')?;
            let mut about = entry[..tab].split(|byte| *byte == b' ');
            Some(Self {
                whole,
                mode: about.next()?,
                blob: about.nth(1)?,
                path: &entry[tab + 1..],
            })
        })
    }

    fn is_in(&self, folder: &[u8]) -> bool {
        let rest = self.path.strip_prefix(folder);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
    }
}

pub(super) fn agents_folders() -> impl Iterator<Item = &'static str> {
    let folder = |of| on_device(of).folder_in_a_project();
    [SHARED]
        .into_iter()
        .chain(Harness::IN_MEH.into_iter().filter_map(folder))
}

pub(super) fn is_instructions(path: &[u8]) -> bool {
    let name = path.rsplit(|byte| *byte == b'/').next();
    let its = |of| on_device(of).instructions_in_a_project();
    let mut all = [SHARED_INSTRUCTIONS]
        .into_iter()
        .chain(Harness::IN_MEH.into_iter().filter_map(its));
    all.any(|its| name == Some(its.as_bytes()))
}

pub(super) fn is_for_agents(path: &[u8]) -> bool {
    let is_theirs = |part: &[u8]| {
        part == SKILL.as_bytes() || agents_folders().any(|folder| part == folder.as_bytes())
    };
    is_instructions(path) || path.split(|byte| *byte == b'/').any(is_theirs)
}

fn leads_to(link: &[u8], target: &[u8]) -> Option<Vec<u8>> {
    let mut parts: Vec<_> = link.split(|byte| *byte == b'/').collect();
    parts.pop();
    if target.starts_with(b"/") {
        return None;
    }
    for part in target.split(|byte| *byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join(&b'/'))
}

pub fn for_agents(repo: PathBuf, commit: &str, copied: &[String]) -> Result<ForAgents> {
    let all = git_bytes(&repo, ["ls-tree", "-r", "-z", "--full-tree", commit])?;
    let theirs = |entry: &Entry| entry.mode != SUBMODULE && is_for_agents(entry.path);
    let mut linked = vec![];
    for link in Entry::all(&all).filter(|entry| entry.mode == LINK && theirs(entry)) {
        let blob = String::from_utf8_lossy(link.blob);
        let target = git_bytes(&repo, ["cat-file", "blob", &blob])?;
        linked.extend(leads_to(link.path, &target));
    }
    let is_linked =
        |entry: &Entry| entry.mode != SUBMODULE && linked.iter().any(|folder| entry.is_in(folder));
    let listed = Entry::all(&all).filter(|entry| theirs(entry) || is_linked(entry));
    let listed = listed.flat_map(|entry| entry.whole).copied().collect();
    let copied = copied.iter().filter(|file| is_for_agents(file.as_bytes()));
    let copied = copied.filter(|file| repo.join(file).is_file());
    Ok(ForAgents {
        listed,
        copied: copied.cloned().collect(),
        repo,
    })
}

impl ForAgents {
    pub fn whats_in_it(&self) -> Result<Vec<u8>> {
        let mut all = self.listed.clone();
        for file in &self.copied {
            let content = read(self.repo.join(file))?;
            all.extend(format!("{file}\0{}\0", content.len()).as_bytes());
            all.extend(content);
        }
        Ok(all)
    }

    pub fn put_in(&self, folder: &Path) -> Result<()> {
        create_dir_all(folder)?;
        if self.listed.is_empty() && self.copied.is_empty() {
            return Ok(());
        }
        let scratch = Scratch::new()?;
        let list = scratch.join("list");
        write(&list, &self.listed)?;
        let index = |args: &[OsString]| {
            let mut git = program::command();
            git.env("GIT_INDEX_FILE", scratch.join("index"));
            git.stdin(File::open(&list)?);
            let args = args.iter().cloned();
            let safely = RUNS_NOTHING_OF_THE_REPOSITORYS.map(OsString::from);
            run(git, &self.repo, safely.into_iter().chain(args)).map(drop)
        };
        index(&["update-index".into(), "-z".into(), "--index-info".into()])?;
        let mut into = OsString::from("--prefix=");
        into.push(folder.join(""));
        index(&["checkout-index".into(), "--all".into(), into])?;
        Ok(copy(&self.repo, folder, &self.copied)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        git::git,
        habitat::{OnUnsaved, comes_back_at, discard},
        repository::{
            clone, fetch,
            fixture::{Repo, commit, give_identity},
            has_no_commits, would_start_at,
        },
    };
    use std::fs::read_to_string;

    fn at_the_start(repo: &Path, copied: &[&str]) -> ForAgents {
        let start = would_start_at(repo).unwrap();
        let copied: Vec<_> = copied.iter().map(|file| (*file).to_owned()).collect();
        for_agents(repo.to_owned(), &start, &copied).unwrap()
    }

    fn put(repo: &Path, into: &Path) {
        at_the_start(repo, &[]).put_in(into).unwrap();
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
    fn a_repository_without_a_commit_starts_nowhere_and_gets_none() {
        let folder = meh_testing::Folder::new();
        git(&folder, ["init", "--quiet"]).unwrap();
        assert_eq!(would_start_at(&folder), None);
        let none = ForAgents::default();
        none.put_in(&folder.join("out")).unwrap();
        assert!(folder.join("out").is_dir());
        assert!(has_no_commits(&folder));
    }

    #[test]
    fn what_a_link_leads_to_and_what_a_project_copies_is_there_too() {
        let repo = Repo::new();
        let own = repo.repo();
        for folder in [".claude", "prompts/more"] {
            create_dir_all(own.join(folder)).unwrap();
        }
        for (target, link) in [
            ("../prompts", "commands"),
            ("../..", "out"),
            ("/etc", "etc"),
        ] {
            std::os::unix::fs::symlink(target, own.join(".claude").join(link)).unwrap();
        }
        write(own.join(".gitignore"), "*.local.*").unwrap();
        commit(&own, "prompts/more/go.md");
        commit(&own, "prompts-of-others.md");
        let copied = [
            ".claude/settings.local.json",
            "key.local.txt",
            ".claude/none",
        ];
        write(own.join(copied[0]), "1").unwrap();
        write(own.join(copied[1]), "secret").unwrap();

        let its = at_the_start(&own, &copied);
        let out = repo.dir.join("out");
        its.put_in(&out).unwrap();
        for file in [".claude/commands/more/go.md", copied[0]] {
            assert!(read_to_string(out.join(file)).is_ok(), "{file}");
        }
        for file in [copied[1], "prompts-of-others.md", "README.md"] {
            assert!(!out.join(file).exists(), "{file}");
        }
        let before = its.whats_in_it().unwrap();
        assert_eq!(at_the_start(&own, &copied).whats_in_it().unwrap(), before);
        write(own.join(copied[0]), "2").unwrap();
        assert_ne!(at_the_start(&own, &copied).whats_in_it().unwrap(), before);
    }

    #[test]
    fn listing_runs_nothing_of_the_repositorys() {
        use std::os::unix::fs::PermissionsExt;
        let repo = Repo::new();
        let own = repo.repo();
        create_dir_all(own.join(".agents")).unwrap();
        commit(&own, ".agents/note.md");
        let ran = repo.dir.join("ran");
        let program = own.join(".git/hooks/post-index-change");
        create_dir_all(program.parent().unwrap()).unwrap();
        write(&program, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
        let may_run = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&program, may_run).unwrap();
        git(
            &own,
            ["config", "core.fsmonitor", program.to_str().unwrap()],
        )
        .unwrap();
        git(&own, ["config", "core.splitIndex", "true"]).unwrap();
        put(&own, &repo.dir.join("out"));
        assert!(repo.dir.join("out/.agents/note.md").exists());
        assert!(!ran.exists());
        let left = std::fs::read_dir(own.join(".git")).unwrap().flatten();
        let mut left = left.map(|its| its.file_name().into_string().unwrap());
        assert!(!left.any(|name| name.starts_with("sharedindex")));
    }

    #[test]
    fn a_thread_without_its_worktree_has_the_skills_it_comes_back_with() {
        let repo = Repo::new();
        let tree = repo.thread("Ship");
        create_dir_all(tree.folder().join(".agents/skills/own")).unwrap();
        commit(tree.folder(), ".agents/skills/own/SKILL.md");
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        let has_its_own = || {
            let at = comes_back_at(&repo.repo(), &tree).unwrap();
            let its = for_agents(repo.repo(), &at, &[]).unwrap();
            !its.listed.is_empty()
        };
        assert!(has_its_own());
        git(&repo.repo(), ["branch", "-D", &tree.branch]).unwrap();
        assert!(has_its_own(), "also once its branch is gone");
        discard(&repo.repo(), &tree).unwrap();
        assert!(comes_back_at(&repo.repo(), &tree).is_err());
    }
}
