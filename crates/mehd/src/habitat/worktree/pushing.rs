use super::{Worktree, branch_ref};
use crate::{
    git::{GitError, Result, git},
    git_proxy::GitProxy,
    remote_git::{self, PushedWith},
};

const NON_FAST_FORWARD_MARKERS: [&str; 2] = ["(non-fast-forward)", "(fetch first)"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushContext {
    Host,
    Sandbox,
}

pub fn push(tree: &Worktree, git_proxy: Option<&GitProxy>) -> Result<PushedWith> {
    ensure_on_thread_branch(tree, PushContext::Host)?;
    let own = branch_ref(&tree.branch);
    let to = format!("{own}:{own}");
    remote_git::push(&tree.path, &to, git_proxy).map_err(|error| format_push_error(tree, error))
}

pub fn ensure_on_thread_branch(tree: &Worktree, context: PushContext) -> Result<()> {
    let on = git(&tree.path, ["symbolic-ref", "--quiet", "HEAD"]).ok();
    let on = on.as_deref().and_then(|on| on.strip_prefix("refs/heads/"));
    match off_branch_error(&tree.branch, on, context) {
        Some(why) => Err(GitError::Git(why)),
        None => Ok(()),
    }
}

pub fn off_branch_error(branch: &str, on: Option<&str>, context: PushContext) -> Option<String> {
    let (is_on, first) = match on {
        Some(on) if on == branch => return None,
        Some(on) => (
            format!("You're on `{on}`"),
            "Commit what you have first. If you didn't make this branch, do that on a new one, with \
             `git switch -c` and a new name.",
        ),
        None => (
            "You're on no branch".to_owned(),
            "If a rebase is under way, finish it first. If not, commit what you have and keep it \
             with `git switch -c` and a new name.",
        ),
    };
    let apart = match context {
        PushContext::Host => {
            "put only its commits on a new branch made for it, push that with git and open the \
             pull request with gh. meh follows it too."
                .to_owned()
        }
        PushContext::Sandbox => format!(
            "start another thread for it with thread_start. That one starts from `{branch}` and \
             doesn't get these commits, so tell it what to change."
        ),
    };
    Some(format!(
        "{is_on}, and pr_open only pushes this thread's own branch, `{branch}`. Nothing was \
         pushed. {first}\n\
         - If the work belongs in this thread's pull request, run `git switch {branch}`. If \
         that branch is gone, make it again with `git switch -c {branch} <commit>`, from a commit \
         that has nothing else in it. Bring over only the commits that belong \
         there, with `git cherry-pick`, and call pr_open again. Never reset `{branch}` to get \
         there: that can lose commits.\n\
         - If it belongs in another pull request, {apart}"
    ))
}

pub fn format_push_error(tree: &Worktree, error: GitError) -> GitError {
    let GitError::Git(said) = &error else {
        return error;
    };
    if !NON_FAST_FORWARD_MARKERS
        .iter()
        .any(|why| said.contains(why))
    {
        return error;
    }
    let branch = &tree.branch;
    GitError::Git(format!(
        "GitHub has commits on `{branch}` that yours doesn't, so git refused the push. Fetch them \
         and look at each first. If somebody else made any, bring those in and call pr_open again. \
         Only if all of them are your own, from before a rebase or an amend, replace them with \
         `git push --force-with-lease={branch}:<the last commit you looked at> origin \
         {branch}:{branch}`."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::fixture::{Repo, commit};

    fn there(tree: &Worktree) -> Option<String> {
        let all = git(
            &tree.path,
            ["ls-remote", "origin", &branch_ref(&tree.branch)],
        )
        .unwrap();
        all.split_whitespace().next().map(str::to_owned)
    }

    fn refused(tree: &Worktree) -> String {
        push(tree, None).unwrap_err().to_string()
    }

    #[test]
    fn only_its_own_branch_is_pushed_and_what_to_do_instead_loses_nothing() {
        let repo = Repo::new();
        let tree = repo.thread("Fix race");
        let run = |args: &str| git(&tree.path, args.split(' ')).unwrap();
        let own = &tree.branch;
        commit(&tree.path, "first");
        push(&tree, None).unwrap();
        let first = run("rev-parse HEAD");
        assert_eq!(there(&tree).as_ref(), Some(&first));

        run("switch --quiet -c second");
        commit(&tree.path, "unrelated");
        commit(&tree.path, "belongs");
        let said = refused(&tree);
        assert!(said.starts_with("You're on `second`"), "{said}");
        assert!(said.contains("Nothing was pushed"), "{said}");
        assert!(said.contains("with gh"), "{said}");
        assert!(!said.contains("-C") && !said.contains("force"), "{said}");
        assert_eq!(there(&tree).as_ref(), Some(&first));
        let again = format!("switch -c {own}");
        assert!(said.contains(&format!("`git {again} <commit>`")), "{said}");
        let isnt_gone = git(&tree.path, again.split(' ')).unwrap_err().to_string();
        assert!(isnt_gone.contains("already exists"), "{isnt_gone}");

        assert!(said.contains(&format!("`git switch {own}`")), "{said}");
        run(&format!("switch --quiet {own}"));
        run("cherry-pick second");
        push(&tree, None).unwrap();
        assert_eq!(there(&tree), Some(run("rev-parse HEAD")));
        assert_eq!(run("log --format=%s main..HEAD"), "belongs\nfirst");

        run("checkout --quiet --detach");
        let said = refused(&tree);
        assert!(said.starts_with("You're on no branch"), "{said}");
        assert!(said.contains("finish it first"), "{said}");
        let said = ensure_on_thread_branch(&tree, PushContext::Sandbox).unwrap_err();
        assert!(said.to_string().contains("thread_start"), "{said}");
        assert!(!said.to_string().contains("gh."), "it has none: {said}");
    }

    #[test]
    fn a_renamed_branch_gets_its_name_back() {
        let repo = Repo::new();
        let tree = repo.thread("Fix race");
        commit(&tree.path, "first");
        git(&tree.path, ["branch", "-m", "fix/mine"]).unwrap();
        assert!(refused(&tree).contains("that branch is gone"));
        git(
            &tree.path,
            ["switch", "--quiet", "-c", &tree.branch, "fix/mine"],
        )
        .unwrap();
        push(&tree, None).unwrap();
        assert!(there(&tree).is_some());
    }

    #[test]
    fn a_push_git_refuses_replaces_only_what_was_looked_at() {
        let repo = Repo::new();
        let tree = repo.thread("Fix race");
        let own = &tree.branch;
        commit(&tree.path, "first");
        push(&tree, None).unwrap();
        let looked_at = there(&tree).unwrap();
        git(&tree.path, ["commit", "--quiet", "--amend", "-m", "again"]).unwrap();
        let said = refused(&tree);
        assert_eq!(there(&tree).as_ref(), Some(&looked_at));
        let lease = format!("--force-with-lease={own}:");
        let to = format!("{own}:{own}");
        let command = format!("git push {lease}<the last commit you looked at> origin {to}");
        assert!(said.contains(&format!("`{command}`")), "{said}");

        let replaces = |seen: &str| {
            let lease = format!("{lease}{seen}");
            git(&tree.path, ["push", "--quiet", &lease, "origin", &to])
        };
        let main = git(&tree.path, ["rev-parse", "main"]).unwrap();
        assert!(replaces(&main).is_err(), "something newer is there");
        assert_eq!(there(&tree).as_ref(), Some(&looked_at));
        replaces(&looked_at).unwrap();
        push(&tree, None).unwrap();
        assert_ne!(there(&tree), Some(looked_at));
    }
}
