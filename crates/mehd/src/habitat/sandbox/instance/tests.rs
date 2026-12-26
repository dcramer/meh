use super::{
    super::{
        clone::{New, create},
        fixture::{Inhabited, Project},
    },
    *,
};
use crate::{git::git, habitat::Repo, repository::fixture::commit};
use std::sync::RwLock;

struct OneRepo {
    at: PathBuf,
    turn: RwLock<()>,
}

impl Repos for OneRepo {
    fn repo_of(&self, _: ThreadId) -> Result<Repo<'_>, WorkerError> {
        Ok(Repo::while_it_stays(
            self.at.clone(),
            self.turn.read().unwrap(),
        ))
    }
}

fn a_sandbox(project: &Project) -> Sandbox {
    let thread = ThreadId::made_at(1);
    let layout = SandboxLayout::for_thread(&project.fixture.dir.join("rooms"), thread);
    layout.create_dirs().unwrap();
    let tree = create(&New {
        store: &project.store,
        repo: &project.repo(),
        root: &project.fixture.dir.join("trees"),
        git: &layout.git_dir(),
        title: "Fix race",
        from: "main",
    });
    Sandbox {
        thread,
        repos: Arc::new(OneRepo {
            at: project.repo(),
            turn: RwLock::default(),
        }),
        runtime: Arc::new(Inhabited {
            is_older: false,
            lies: Box::new(|_| {}),
        }),
        tree: tree.unwrap(),
        instance: SandboxInstance {
            room: layout,
            store: project.store.clone(),
            repository: "acme/api".to_owned(),
        },
    }
}

async fn is_put_away_with_commits_that_cant_come_home(project: &Project) -> (Sandbox, String) {
    let its = a_sandbox(project);
    commit(&its.tree.path, "only-there");
    let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
    let elsewhere = elsewhere(project);
    let add = ["worktree", "add", "--quiet", &elsewhere, &its.tree.branch];
    git(&project.repo(), add).unwrap();
    let staged = its.put_away(OnUnsaved::SaveSome).await.unwrap().unwrap();
    staged.delete().unwrap();
    assert!(its.is_away());
    assert_eq!(branches_with(project, &head), "");
    (its, head)
}

fn elsewhere(project: &Project) -> String {
    let elsewhere = project.fixture.dir.join("elsewhere");
    elsewhere.to_str().unwrap().to_owned()
}

fn branches_with(project: &Project, commit: &str) -> String {
    if !project.has(commit) {
        return String::new();
    }
    let its = ["branch", "--format=%(refname:short)", "--contains", commit];
    git(&project.repo(), its).unwrap()
}

#[tokio::test]
async fn commits_that_couldnt_come_home_do_before_a_sandbox_is_deleted() {
    let project = Project::new();
    let (its, head) = is_put_away_with_commits_that_cant_come_home(&project).await;
    let remove = ["worktree", "remove", &elsewhere(&project)];
    git(&project.repo(), remove).unwrap();
    its.discard(false).await.unwrap();
    assert_eq!(branches_with(&project, &head), its.tree.branch);
    assert!(!its.instance.room.exists());
}

#[tokio::test]
async fn a_worktree_where_a_sandboxs_was_stays_and_its_own_commits_come_home() {
    let project = Project::new();
    let (its, head) = is_put_away_with_commits_that_cant_come_home(&project).await;
    let remove = ["worktree", "remove", &elsewhere(&project)];
    git(&project.repo(), remove).unwrap();
    let path = its.tree.path.to_str().unwrap();
    git(
        &project.repo(),
        ["worktree", "add", "-q", "-b", "other", path],
    )
    .unwrap();
    std::fs::write(its.tree.path.join("notes"), "not committed").unwrap();
    its.discard(false).await.unwrap();
    assert_eq!(branches_with(&project, &head), its.tree.branch);
    assert!(its.tree.path.join("notes").exists() && !its.instance.room.exists());
}

#[tokio::test]
async fn commits_that_still_cant_come_home_get_a_branch_of_their_own() {
    let project = Project::new();
    let (its, head) = is_put_away_with_commits_that_cant_come_home(&project).await;
    let taken = format!("{}-sandbox-1/topic", its.tree.branch);
    git(&project.repo(), ["branch", &taken]).unwrap();
    its.discard(false).await.unwrap();
    let own = format!("{}-sandbox-2", its.tree.branch);
    assert_eq!(branches_with(&project, &head), own);
}

#[tokio::test]
async fn a_sandbox_that_came_back_may_have_new_commits() {
    let project = Project::new();
    let its = a_sandbox(&project);
    let staged = its.put_away(OnUnsaved::Save).await.unwrap().unwrap();
    staged.delete().unwrap();
    its.restore().await.unwrap();
    commit(&its.tree.path, "later");
    let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
    std::fs::remove_dir_all(&its.tree.path).unwrap();
    its.discard(true).await.unwrap();
    assert_eq!(branches_with(&project, &head), its.tree.branch);
}

#[tokio::test]
async fn the_name_of_a_branch_means_its_new_end_once_a_sandbox_came_back() {
    for (was_moved, is_dropped) in [(false, false), (false, true), (true, true)] {
        let project = Project::new();
        let (repo, its) = (project.repo(), a_sandbox(&project));
        commit(&its.tree.path, "before");
        if was_moved {
            commit(&repo, "by-the-person");
            git(&repo, ["branch", "--force", &its.tree.branch]).unwrap();
        }
        let staged = its.put_away(OnUnsaved::SaveSome).await.unwrap().unwrap();
        staged.delete().unwrap();
        if is_dropped {
            git(&repo, ["branch", "--quiet", "-D", &its.tree.branch]).unwrap();
        }
        its.restore().await.unwrap();
        its.for_agents().await.unwrap();
        commit(&its.tree.path, "later");
        its.comes_home().await.unwrap();
        let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
        let named = git(&repo, ["rev-parse", &its.tree.branch]).unwrap();
        assert_eq!(named, head, "moved: {was_moved}, dropped: {is_dropped}");
    }
}

async fn is_put_away_with(project: &Project, more: &[&[&str]]) -> (Sandbox, String) {
    let its = a_sandbox(project);
    commit(&its.tree.path, "made-there");
    let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
    for asked in more {
        git(&its.tree.path, *asked).unwrap();
    }
    std::fs::write(its.tree.path.join("notes"), "not committed").unwrap();
    std::fs::write(its.instance.room.agent_dir().join("session.jsonl"), "said").unwrap();
    let staged = its.put_away(OnUnsaved::SaveSome).await.unwrap().unwrap();
    staged.delete().unwrap();
    (its, head)
}

#[tokio::test]
async fn an_expired_sandbox_goes_whole_once_the_repository_has_all_its_commits() {
    let project = Project::new();
    let (its, head) = is_put_away_with(&project, &[&["branch", "same-commits"]]).await;
    for _ in 0..2 {
        its.expire().await.unwrap();
        assert!(!its.instance.room.exists());
    }
    assert_eq!(branches_with(&project, &head), its.tree.branch);
    its.discard(false).await.unwrap();
}

#[tokio::test]
async fn an_expired_sandboxs_commits_that_cant_come_home_get_a_branch_of_their_own() {
    let project = Project::new();
    let (its, head) = is_put_away_with_commits_that_cant_come_home(&project).await;
    its.expire().await.unwrap();
    assert!(!its.instance.room.exists());
    let own = format!("{}-sandbox-1", its.tree.branch);
    assert_eq!(branches_with(&project, &head), own);
}

#[tokio::test]
async fn an_expired_sandbox_stays_until_its_branch_came_home_and_then_goes_at_once() {
    let project = Project::new();
    let (its, head) = is_put_away_with_commits_that_cant_come_home(&project).await;
    let layout = &its.instance.room;
    let aside = project.repo().with_extension("aside");
    std::fs::rename(project.repo(), &aside).unwrap();
    its.expire().await.unwrap_err();
    assert!(layout.git_dir().exists());
    std::fs::rename(&aside, project.repo()).unwrap();
    std::fs::create_dir_all(layout.staged_delete_path().join("in/git")).unwrap();
    its.expire().await.unwrap();
    assert!(!layout.exists() && !layout.staged_delete_path().exists());
    let own = format!("{}-sandbox-1", its.tree.branch);
    assert_eq!(branches_with(&project, &head), own);
}

#[tokio::test]
async fn an_expired_sandbox_keeps_no_other_branches_of_its_own() {
    let on_its_own = &["checkout", "--quiet", "--orphan", "topic"][..];
    let commits = &["commit", "--quiet", "--allow-empty", "--message", "More"][..];
    let project = Project::new();
    let (its, _) = is_put_away_with(&project, &[on_its_own, commits]).await;
    its.expire().await.unwrap();
    assert!(!its.instance.room.exists());
}

#[tokio::test]
async fn off_its_own_branch_its_told_what_to_do_before_anything_comes_home() {
    let project = Project::new();
    let its = a_sandbox(&project);
    commit(&its.tree.path, "only-there");
    let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
    for (does, is_on) in [
        (["branch", "-m", "side"], "You're on `side`"),
        (["switch", "--quiet", "--detach"], "You're on no branch"),
    ] {
        git(&its.tree.path, does).unwrap();
        let why = its.push(None).await.err().unwrap().to_string();
        assert!(why.contains(is_on), "{why}");
        assert!(why.contains("thread_start"), "{why}");
    }
    assert_eq!(branches_with(&project, &head), "");
}
