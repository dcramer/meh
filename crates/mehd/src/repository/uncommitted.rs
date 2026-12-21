use super::{for_agents::agents_folders, would_start_at};
use crate::git::{Result, commit_at, git_bytes};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{canonicalize, read_dir},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const SKILLS: &str = "skills";
const SKILL: &str = "SKILL.md";

pub fn uncommitted_skills(repo: &Path, copied: &[String]) -> Result<BTreeMap<String, PathBuf>> {
    let folders: Vec<_> = agents_folders()
        .map(|folder| where_it_leads(repo, &Path::new(folder).join(SKILLS)))
        .filter(|folder| repo.join(folder).is_dir())
        .collect();
    if folders.is_empty() {
        return Ok(BTreeMap::new());
    }
    let here = commit_at(repo, "HEAD");
    let mut committed = vec![];
    for commit in would_start_at(repo).into_iter().chain(here) {
        let args = ["ls-tree", "-rz", "--name-only", &commit, "--"].map(OsStr::new);
        let its = folders.iter().map(|folder| match folder.as_os_str() {
            top if top.is_empty() => OsStr::new("."),
            folder => folder,
        });
        committed.extend(git_bytes(repo, args.into_iter().chain(its))?);
    }
    let committed = committed.split(|byte| *byte == 0);
    let committed = committed.filter(|path| !path.is_empty());
    let committed = committed.map(|path| Path::new(OsStr::from_bytes(path)));
    let committed: Vec<_> = committed.collect();
    let is_there = |skill: &Path| {
        let mut committed = committed.iter();
        committed.any(|path| path.starts_with(skill) || skill.starts_with(path))
            || copied
                .iter()
                .any(|file| Path::new(file) == skill.join(SKILL))
    };
    let mut found = BTreeMap::new();
    for folder in &folders {
        for entry in read_dir(repo.join(folder))? {
            let name = entry?.file_name();
            let (skill, path) = (folder.join(&name), repo.join(folder).join(&name));
            if let Ok(name) = name.into_string()
                && path.join(SKILL).is_file()
                && !is_there(&skill)
            {
                found.entry(name).or_insert(path);
            }
        }
    }
    Ok(found)
}

fn where_it_leads(repo: &Path, folder: &Path) -> PathBuf {
    let inside = || {
        let (repo, folder) = (canonicalize(repo), canonicalize(repo.join(folder)));
        Some(folder.ok()?.strip_prefix(repo.ok()?).ok()?.to_owned())
    };
    inside().unwrap_or_else(|| folder.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        git::git,
        repository::fixture::{Repo, commit},
    };
    use std::{
        fs::{create_dir_all, write},
        os::unix::fs::symlink,
    };

    fn has(folder: &Path, name: &str) -> String {
        create_dir_all(folder.join(name)).unwrap();
        write(folder.join(name).join(SKILL), name).unwrap();
        name.to_owned()
    }

    #[test]
    fn only_skills_a_new_thread_wouldnt_have_are_uncommitted() {
        let repo = Repo::new();
        let own = repo.repo();
        let names = |copied: &[&str]| -> Vec<_> {
            let copied: Vec<_> = copied.iter().map(|file| (*file).to_owned()).collect();
            let found = uncommitted_skills(&own, &copied).unwrap();
            assert!(found.values().all(|folder| folder.join(SKILL).is_file()));
            found.into_keys().collect()
        };
        assert!(names(&[]).is_empty());

        let shared = own.join(".agents/skills");
        has(&shared, "ship");
        commit(&own, ".agents/skills/ship/more.md");
        git(&own, ["push", "--quiet", "origin", "main"]).unwrap();
        git(&own, ["remote", "set-head", "origin", "main"]).unwrap();
        write(shared.join("ship/SKILL.md"), "changed").unwrap();
        write(shared.join("ship/new.md"), "new").unwrap();
        create_dir_all(shared.join("not-one")).unwrap();
        has(&shared, "mine");
        write(own.join(".gitignore"), "ignored").unwrap();
        has(&shared, "ignored");
        let elsewhere = repo.dir.join("elsewhere");
        has(&elsewhere, "linked");
        symlink(elsewhere.join("linked"), shared.join("linked")).unwrap();
        create_dir_all(own.join(".claude")).unwrap();
        symlink("../.agents/skills", own.join(".claude/skills")).unwrap();
        has(&own.join(".codex/skills"), "mine");
        has(&own.join(".codex/skills"), "theirs");
        assert_eq!(names(&[]), ["ignored", "linked", "mine", "theirs"]);
        assert_eq!(
            names(&[".agents/skills/ignored/SKILL.md", ".codex/skills/theirs"]),
            ["linked", "mine", "theirs"],
            "a project copies files into each worktree, not folders"
        );
        git(&own, ["add", ".agents/skills/mine"]).unwrap();
        assert!(names(&[]).contains(&"mine".to_owned()), "only added");
        std::fs::remove_file(own.join(".claude/skills")).unwrap();
        symlink("..", own.join(".claude/skills")).unwrap();
        has(&own, "at-the-top");
        assert!(names(&[]).contains(&"at-the-top".to_owned()));

        git(&own, ["reset", "--quiet", "--hard", "HEAD~1"]).unwrap();
        has(&shared, "ship");
        assert!(!names(&[]).contains(&"ship".to_owned()), "main has it");
    }
}
