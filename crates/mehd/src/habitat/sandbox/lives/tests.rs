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
    let room = Room::of(&project.fixture.dir.join("rooms"), thread);
    room.make().unwrap();
    let tree = create(&New {
        store: &project.store,
        repo: &project.repo(),
        root: &project.fixture.dir.join("trees"),
        git: &room.git(),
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
        lodging: Lodging {
            room,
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
    let leaving = its.put_away(OnUnsaved::SaveSome).await.unwrap().unwrap();
    leaving.delete().unwrap();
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
    assert!(!its.lodging.room.is_made());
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
    assert!(its.tree.path.join("notes").exists() && !its.lodging.room.is_made());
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
    let leaving = its.put_away(OnUnsaved::Save).await.unwrap().unwrap();
    leaving.delete().unwrap();
    its.restore().await.unwrap();
    commit(&its.tree.path, "later");
    let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
    std::fs::remove_dir_all(&its.tree.path).unwrap();
    its.discard(true).await.unwrap();
    assert_eq!(branches_with(&project, &head), its.tree.branch);
}

async fn is_put_away_with(project: &Project, more: &[&[&str]]) -> (Sandbox, String) {
    let its = a_sandbox(project);
    commit(&its.tree.path, "made-there");
    let head = git(&its.tree.path, ["rev-parse", "HEAD"]).unwrap();
    for asked in more {
        git(&its.tree.path, *asked).unwrap();
    }
    std::fs::write(its.tree.path.join("notes"), "not committed").unwrap();
    std::fs::write(its.lodging.room.agent().join("session.jsonl"), "said").unwrap();
    let leaving = its.put_away(OnUnsaved::SaveSome).await.unwrap().unwrap();
    leaving.delete().unwrap();
    (its, head)
}

#[tokio::test]
async fn an_expired_sandbox_goes_whole_once_the_repository_has_all_its_commits() {
    let project = Project::new();
    let (its, head) = is_put_away_with(&project, &[&["branch", "same-commits"]]).await;
    for _ in 0..2 {
        its.expire().await.unwrap();
        assert!(!its.lodging.room.is_made());
    }
    assert_eq!(branches_with(&project, &head), its.tree.branch);
    its.discard(false).await.unwrap();
}

#[tokio::test]
async fn an_expired_sandboxs_commits_that_cant_come_home_get_a_branch_of_their_own() {
    let project = Project::new();
    let (its, head) = is_put_away_with_commits_that_cant_come_home(&project).await;
    its.expire().await.unwrap();
    assert!(!its.lodging.room.is_made());
    let own = format!("{}-sandbox-1", its.tree.branch);
    assert_eq!(branches_with(&project, &head), own);
}

#[tokio::test]
async fn an_expired_sandbox_with_more_commits_keeps_only_its_repository() {
    let on_its_own = &["checkout", "--quiet", "--orphan", "topic"][..];
    let detached = &["checkout", "--quiet", "--detach"][..];
    let commits = &["commit", "--quiet", "--allow-empty", "--message", "More"][..];
    let tagged = &["tag", "kept"][..];
    let back = &["checkout", "--quiet", "-"][..];
    let all = [
        &[on_its_own, commits][..],
        &[detached, commits],
        &[detached, commits, tagged, back],
    ];
    for more in all {
        let project = Project::new();
        let (its, _) = is_put_away_with(&project, more).await;
        let room = &its.lodging.room;
        std::fs::write(room.inside().join("next-port"), "4000").unwrap();
        for _ in 0..2 {
            its.expire().await.unwrap();
            assert!(room.git().exists() && !room.home().exists(), "{more:?}");
            let left = std::fs::read_dir(room.folder()).unwrap().count();
            assert_eq!(left, 1, "{more:?}");
        }
    }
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
