use crate::{
    git::{GitError, git, git_bytes},
    repository::remote,
};
use meh_proto::remote::github_repository;
use std::path::Path;

const A_SUBMODULE: &[u8] = b"160000 ";
const IN_LFS: [&str; 5] = [
    "grep",
    "--quiet",
    "-E",
    "-e",
    r"^[^#].*[[:space:]]filter=lfs",
];
const ATTRIBUTES: &str = ":(top,glob)**/.gitattributes";

#[derive(Debug, thiserror::Error)]
pub enum WhyNot {
    #[error("a project needs a repository on GitHub to have a sandbox")]
    NotOnGithub,
    #[error("a repository with submodules can't have a sandbox yet")]
    Submodules,
    #[error("a repository that uses Git LFS can't have a sandbox yet")]
    Lfs,
    #[error("a sparse checkout can't have a sandbox yet")]
    Sparse,
    #[error(
        "this repository was cloned without all of its history, so it can't have a sandbox. Clone it again in full"
    )]
    Incomplete,
    #[error(transparent)]
    Git(#[from] GitError),
}

pub fn github_repository_of(repo: &Path, from: &str) -> Result<String, WhyNot> {
    let on_github = remote(repo).and_then(|remote| github_repository(&remote));
    let repository = on_github.ok_or(WhyNot::NotOnGithub)?;
    if is_set(repo, &["--type=bool", "--get", "core.sparseCheckout"])? {
        return Err(WhyNot::Sparse);
    }
    let is_shallow = git(repo, ["rev-parse", "--is-shallow-repository"])? == "true";
    if is_shallow || is_set(repo, &["--get-regexp", r"^remote\..*\.promisor$"])? {
        return Err(WhyNot::Incomplete);
    }
    let start = format!("{from}^{{commit}}");
    let start = git(repo, ["rev-parse", "--verify", "--end-of-options", &start])?;
    let files = git_bytes(repo, ["ls-tree", "-r", "-z", "--full-tree", &start])?;
    let mut files = files.split(|byte| *byte == 0);
    if files.any(|file| file.starts_with(A_SUBMODULE)) {
        return Err(WhyNot::Submodules);
    }
    if said_yes(git(repo, IN_LFS.iter().chain(&[&*start, "--", ATTRIBUTES])))?.is_some() {
        return Err(WhyNot::Lfs);
    }
    Ok(repository)
}

fn is_set(repo: &Path, which: &[&str]) -> Result<bool, GitError> {
    let said = said_yes(git(repo, ["config"].iter().chain(which)))?;
    Ok(said.is_some_and(|said| !said.ends_with("false")))
}

fn said_yes(said: Result<String, GitError>) -> Result<Option<String>, GitError> {
    match said {
        Err(GitError::Git(why)) if why.is_empty() => Ok(None),
        said => said.map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::fixture::{Repo, commit};
    use std::fs;

    const ON_GITHUB: &str = "https://github.com/acme/api.git";

    fn on_github() -> Repo {
        let repo = Repo::new();
        git(&repo.repo(), ["remote", "set-url", "origin", ON_GITHUB]).unwrap();
        repo
    }

    fn why_not(repo: &Path) -> WhyNot {
        github_repository_of(repo, "HEAD").unwrap_err()
    }

    #[test]
    fn a_plain_repository_on_github_is_fine_and_any_other_isnt() {
        let repo = on_github();
        fs::write(
            repo.repo().join(".gitattributes"),
            "# *.psd filter=lfs\n*.rs text\n",
        )
        .unwrap();
        commit(&repo.repo(), "file");
        git(&repo.repo(), ["config", "core.sparseCheckout", "false"]).unwrap();
        let named = |from: &str| github_repository_of(&repo.repo(), from);
        assert_eq!(named("main").unwrap(), "acme/api");
        assert!(matches!(named("--help"), Err(WhyNot::Git(_))));

        for elsewhere in ["https://gitlab.com/acme/api.git", "/srv/github.com/acme"] {
            git(&repo.repo(), ["remote", "set-url", "origin", elsewhere]).unwrap();
            assert!(matches!(why_not(&repo.repo()), WhyNot::NotOnGithub));
        }
        git(&repo.repo(), ["remote", "remove", "origin"]).unwrap();
        assert!(matches!(why_not(&repo.repo()), WhyNot::NotOnGithub));
    }

    #[test]
    fn what_a_sandbox_cant_do_yet_is_refused_by_name() {
        let submodules = on_github();
        let head = git(&submodules.repo(), ["rev-parse", "HEAD"]).unwrap();
        let link = format!("160000,{head},vendor/lib");
        let add = ["update-index", "--add", "--cacheinfo", &link];
        git(&submodules.repo(), add).unwrap();
        git(&submodules.repo(), ["commit", "--quiet", "-m", "link"]).unwrap();
        assert!(matches!(why_not(&submodules.repo()), WhyNot::Submodules));

        let lfs = on_github();
        fs::create_dir(lfs.repo().join("art")).unwrap();
        for folder in ["art", "."] {
            let file = lfs.repo().join(folder).join(".gitattributes");
            fs::write(&file, "*.psd -text filter=lfs\n").unwrap();
            commit(&lfs.repo(), "file");
            assert!(matches!(why_not(&lfs.repo()), WhyNot::Lfs), "{folder}");
            fs::remove_file(file).unwrap();
        }

        let sparse = on_github();
        git(&sparse.repo(), ["sparse-checkout", "set", "src"]).unwrap();
        assert!(matches!(why_not(&sparse.repo()), WhyNot::Sparse));

        let full = Repo::new();
        commit(&full.repo(), "second");
        let from = format!("file://{}", full.repo().display());
        for (name, how) in [("shallow", "--depth=1"), ("partial", "--filter=blob:none")] {
            let to = full.dir.join(name);
            git(&full.repo(), ["config", "uploadpack.allowFilter", "true"]).unwrap();
            let clone = ["clone", "--quiet", how, &from, to.to_str().unwrap()];
            git(&full.dir, clone).unwrap();
            git(&to, ["remote", "set-url", "origin", ON_GITHUB]).unwrap();
            assert!(matches!(why_not(&to), WhyNot::Incomplete), "{name}");
        }
    }
}
