use super::{GIVES_UP, Result, copy, git, git_bytes, run, through};
use crate::{git as program, harness::on_device, passage::Passage, scratch::Scratch};
use meh_proto::profile::Harness;
use std::{
    ffi::OsString,
    fs::{File, create_dir_all, read, write},
    path::{Path, PathBuf},
};

const SHARED: &str = ".agents";
const SKILL: &[u8] = b"SKILL.md";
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

pub struct Source {
    repo: PathBuf,
    commit: String,
    there: Option<(Scratch, Option<Passage>)>,
}

#[derive(Default)]
pub struct ForAgents {
    from: Option<Source>,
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

fn is_for_agents(path: &[u8]) -> bool {
    let is_theirs = |part: &[u8]| {
        let folder = |of| on_device(of).folder_in_a_project();
        let mut folders = Harness::ALL.into_iter().filter_map(folder).chain([SHARED]);
        part == SKILL || folders.any(|folder| part == folder.as_bytes())
    };
    path.split(|byte| *byte == b'/').any(is_theirs)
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

impl Source {
    pub fn here(repo: PathBuf, commit: String) -> Self {
        Self {
            repo,
            commit,
            there: None,
        }
    }

    pub fn glimpse(remote: &str, passage: Option<Passage>) -> Result<Self> {
        let repo = Scratch::new()?;
        git(&repo, ["init", "--quiet", "--template="])?;
        git(&repo, ["remote", "add", "--", "origin", remote])?;
        let mut its = Self {
            repo: repo.to_path_buf(),
            commit: String::new(),
            there: Some((repo, passage)),
        };
        its.fetch(&["--depth=1", "origin", "HEAD"], None)?;
        its.commit = git(&its.repo, ["rev-parse", "FETCH_HEAD"])?;
        Ok(its)
    }

    fn fetch(&self, what: &[&str], list: Option<File>) -> Result<()> {
        let Some((_, passage)) = &self.there else {
            return Ok(());
        };
        let mut git = through(passage.as_ref());
        if let Some(list) = list {
            git.stdin(list);
        }
        let without_files = ["fetch", "--quiet", "--no-tags", "--filter=blob:none"];
        let args = GIVES_UP.iter().chain(&without_files).chain(what);
        run(git, &self.repo, args).map(drop)
    }

    fn get(&self, blobs: &[&[u8]]) -> Result<()> {
        if blobs.is_empty() || self.there.is_none() {
            return Ok(());
        }
        let list = self.repo.join(".git/for-agents");
        write(&list, blobs.join(&b'\n'))?;
        self.fetch(&["--stdin", "origin"], Some(File::open(list)?))
    }

    pub fn for_agents(self, copied: &[String]) -> Result<ForAgents> {
        let args = ["ls-tree", "-r", "-z", "--full-tree", &self.commit];
        let all = git_bytes(&self.repo, args)?;
        let theirs = |entry: &Entry| entry.mode != SUBMODULE && is_for_agents(entry.path);
        let links: Vec<_> = Entry::all(&all)
            .filter(|entry| entry.mode == LINK && theirs(entry))
            .collect();
        let blobs: Vec<_> = links.iter().map(|link| link.blob).collect();
        self.get(&blobs)?;
        let mut linked = vec![];
        for link in links {
            let blob = String::from_utf8_lossy(link.blob);
            let target = git_bytes(&self.repo, ["cat-file", "blob", &blob])?;
            linked.extend(leads_to(link.path, &target));
        }
        let is_linked = |entry: &Entry| {
            entry.mode != SUBMODULE && linked.iter().any(|folder| entry.is_in(folder))
        };
        let listed = Entry::all(&all).filter(|entry| theirs(entry) || is_linked(entry));
        let listed = listed.flat_map(|entry| entry.whole).copied().collect();
        let copied = copied.iter().filter(|file| is_for_agents(file.as_bytes()));
        let copied = copied.filter(|file| self.repo.join(file).is_file());
        Ok(ForAgents {
            listed,
            copied: copied.cloned().collect(),
            from: Some(self),
        })
    }
}

impl ForAgents {
    pub fn whats_in_it(&self) -> Result<Vec<u8>> {
        let mut all = self.listed.clone();
        for (from, file) in self.from.iter().flat_map(|from| {
            let files = self.copied.iter();
            files.map(move |file| (from, file))
        }) {
            let content = read(from.repo.join(file))?;
            all.extend(format!("{file}\0{}\0", content.len()).as_bytes());
            all.extend(content);
        }
        Ok(all)
    }

    pub fn get(&self) -> Result<()> {
        let blobs: Vec<_> = Entry::all(&self.listed).map(|entry| entry.blob).collect();
        self.from.as_ref().map_or(Ok(()), |from| from.get(&blobs))
    }

    pub fn put_in(&self, folder: &Path) -> Result<()> {
        create_dir_all(folder)?;
        let Some(Source { repo, .. }) = &self.from else {
            return Ok(());
        };
        let scratch = Scratch::new()?;
        let list = scratch.join("list");
        write(&list, &self.listed)?;
        let index = |args: &[OsString]| {
            let mut git = program::command();
            git.env("GIT_INDEX_FILE", scratch.join("index"));
            git.stdin(File::open(&list)?);
            let args = args.iter().cloned();
            let safely = RUNS_NOTHING_OF_THE_REPOSITORYS.map(OsString::from);
            run(git, repo, safely.into_iter().chain(args)).map(drop)
        };
        index(&["update-index".into(), "-z".into(), "--index-info".into()])?;
        let mut into = OsString::from("--prefix=");
        into.push(folder.join(""));
        index(&["checkout-index".into(), "--all".into(), into])?;
        Ok(copy(repo, folder, &self.copied)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::{
        clone, comes_back_at, discard, fetch, has_no_commits, remove,
        tests::{Repo, commit, give_identity},
        would_start_at,
    };
    use std::fs::read_to_string;

    fn at_the_start(repo: &Path, copied: &[&str]) -> ForAgents {
        let start = would_start_at(repo).unwrap();
        let copied: Vec<_> = copied.iter().map(|file| (*file).to_owned()).collect();
        let from = Source::here(repo.to_owned(), start);
        from.for_agents(&copied).unwrap()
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
    fn a_glimpse_has_only_what_agents_read_and_the_newest_of_that() {
        let repo = Repo::new();
        let own = repo.repo();
        create_dir_all(own.join(".agents/skills/ship")).unwrap();
        commit(&own, ".agents/skills/ship/SKILL.md");
        commit(&own, "big.bin");
        git(&own, ["push", "--quiet", "origin", "main"]).unwrap();
        let remote = repo.dir.join("remote.git");
        git(&remote, ["config", "uploadpack.allowFilter", "true"]).unwrap();
        let remote = format!("file://{}", remote.display());

        let glimpse = Source::glimpse(&remote, None).unwrap();
        assert_eq!(glimpse.commit, git(&own, ["rev-parse", "main"]).unwrap());
        let its = glimpse.for_agents(&[]).unwrap();
        its.get().unwrap();
        let has = |file: &str| {
            let file = git(&own, ["rev-parse", &format!("main:{file}")]).unwrap();
            let all = ["cat-file", "--batch-all-objects", "--batch-check"];
            let there = &its.from.as_ref().unwrap().repo;
            git(there, all).unwrap().contains(&file)
        };
        assert!(has(".agents/skills/ship/SKILL.md") && !has("big.bin"));
        let out = repo.dir.join("out");
        its.put_in(&out).unwrap();
        assert!(read_to_string(out.join(".agents/skills/ship/SKILL.md")).is_ok());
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
        create_dir_all(tree.path.join(".agents/skills/own")).unwrap();
        commit(&tree.path, ".agents/skills/own/SKILL.md");
        remove(&repo.repo(), &tree).unwrap();
        let has_its_own = || {
            let at = comes_back_at(&repo.repo(), &tree).unwrap();
            let its = Source::here(repo.repo(), at).for_agents(&[]).unwrap();
            !its.listed.is_empty()
        };
        assert!(has_its_own());
        git(&repo.repo(), ["branch", "-D", &tree.branch]).unwrap();
        assert!(has_its_own(), "also once its branch is gone");
        discard(&repo.repo(), &tree).unwrap();
        assert!(comes_back_at(&repo.repo(), &tree).is_err());
    }
}
