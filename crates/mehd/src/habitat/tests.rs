use super::*;
use crate::{
    git::git,
    repository::fixture::{Repo as Fixture, commit},
    store::Local,
};
use std::{
    fs,
    sync::{Arc, Mutex, PoisonError, RwLock},
};

struct OneRepo {
    at: Mutex<PathBuf>,
    turn: RwLock<()>,
}

impl Repos for OneRepo {
    fn repo_of(&self, _: ThreadId) -> Result<Repo<'_>, WorkerError> {
        let stays = self.turn.read().unwrap_or_else(PoisonError::into_inner);
        let path = self.at.lock().unwrap().clone();
        Ok(Repo::while_it_stays(path, stays))
    }
}

struct Lives {
    fixture: Fixture,
    repos: Arc<OneRepo>,
    habitat: Arc<dyn Habitat>,
}

fn lives(fixture: Fixture, tree: Worktree, repo: PathBuf, is_chat: bool) -> Lives {
    let repos = Arc::new(OneRepo {
        at: Mutex::new(repo),
        turn: RwLock::default(),
    });
    let local = Local {
        worktree: tree,
        is_chat,
        ..Local::default()
    };
    let host = Host::new(ThreadId::made_at(1), repos.clone(), &local);
    Lives {
        fixture,
        repos,
        habitat: Arc::new(host),
    }
}

fn a_thread() -> Lives {
    let fixture = Fixture::new();
    let (tree, repo) = (fixture.thread("Fix race"), fixture.repo());
    lives(fixture, tree, repo, false)
}

impl Lives {
    async fn is_put_away(&self, on_unsaved: OnUnsaved) -> bool {
        let how = PutAway {
            on_unsaved,
            merged_at: None,
        };
        let leaving = self.habitat.put_away(how).await.unwrap();
        leaving.map(|leaving| leaving.delete().unwrap()).is_some()
    }

    fn has(&self, file: &str) -> bool {
        self.habitat.runs_in().join(file).exists()
    }
}

#[tokio::test]
async fn a_thread_comes_back_with_all_it_had() {
    let its = a_thread();
    assert!(its.habitat.is_untouched().await.unwrap());
    commit(&its.habitat.runs_in(), "committed");
    fs::write(its.habitat.runs_in().join("untracked"), "u").unwrap();
    assert!(!its.habitat.is_untouched().await.unwrap());
    assert_eq!(its.habitat.changes().await.unwrap().len(), 2);

    assert!(!its.is_put_away(OnUnsaved::Keep).await);
    assert!(its.habitat.is_there());
    assert!(its.is_put_away(OnUnsaved::Save).await);
    assert!(!its.habitat.is_there());
    assert!(!its.habitat.has_nothing_saved().await.unwrap());

    let restored = its.habitat.restore().await.unwrap();
    assert!(matches!(restored, Restored::AsItWas));
    assert!(its.has("committed") && its.has("untracked"));
}

#[tokio::test]
async fn a_thread_goes_on_after_its_repository_moved() {
    let its = a_thread();
    commit(&its.habitat.runs_in(), "committed");
    assert!(its.is_put_away(OnUnsaved::Save).await);
    let to = its.fixture.dir.join("moved");
    fs::rename(its.fixture.repo(), &to).unwrap();
    assert!(its.habitat.restore().await.is_err());
    *its.repos.at.lock().unwrap() = to;
    its.habitat.restore().await.unwrap();
    assert!(its.has("committed"));
}

#[tokio::test]
async fn a_chat_that_was_forgotten_starts_over_where_it_was() {
    let fixture = Fixture::new();
    let repo = fixture.dir.join("chat");
    start_chat(&repo).unwrap();
    let new = NewTree {
        repo: repo.clone(),
        root: fixture.dir.join("chats"),
        title: "Ideas".to_owned(),
        from: "HEAD".to_owned(),
    };
    let (tree, _) = make(&new, None).unwrap();
    let its = lives(fixture, tree.clone(), repo.clone(), true);
    fs::write(its.habitat.runs_in().join("notes"), "n").unwrap();
    its.habitat.discard().await.unwrap();
    fs::remove_dir_all(&repo).unwrap();

    let Restored::StartedOver(again) = its.habitat.restore().await.unwrap() else {
        panic!("its repository is gone, so nothing can be as it was");
    };
    assert_eq!(
        (again.folder(), &again.branch),
        (tree.folder(), &tree.branch)
    );
    assert_eq!(again.base, git(&repo, ["rev-parse", "HEAD"]).unwrap());
    assert!(its.habitat.is_there() && !its.has("notes"));
}

#[tokio::test]
async fn what_a_chat_has_is_committed_for_its_subthread() {
    let its = a_thread();
    fs::write(its.habitat.runs_in().join("notes"), "n").unwrap();
    its.habitat.commit_all("For a subthread").await.unwrap();
    let from = its.habitat.comes_back_at().await.unwrap();
    let files = ["ls-tree", "--name-only", &from];
    let files = git(&its.fixture.repo(), files).unwrap();
    assert!(files.lines().any(|file| file == "notes"));
}

#[tokio::test]
async fn a_pull_request_is_opened_where_its_worktree_pushed() {
    let its = a_thread();
    let (tree, repo) = (its.habitat.runs_in(), its.fixture.repo());
    let fork = its.fixture.dir.join("fork.git");
    let fork = fork.to_str().unwrap();
    git(&repo, ["clone", "--quiet", "--bare", ".", fork]).unwrap();
    git(&repo, ["config", "extensions.worktreeConfig", "true"]).unwrap();
    git(&repo, ["config", "--unset-all", "remote.origin.url"]).unwrap();
    let own = |key: &str, value: &str| git(&tree, ["config", "--worktree", key, value]).unwrap();
    own("remote.origin.pushurl", fork);
    own("remote.origin.url", "https://github.com/me/api.git");
    own("remote.upstream.url", "https://github.com/acme/api.git");
    commit(&tree, "committed");

    let pushed = its.habitat.push(None).await.unwrap();
    assert_eq!(pushed.origin.as_deref(), Some("me/api"));
    assert_eq!(pushed.upstream.as_deref(), Some("acme/api"));
    let there = git(Path::new(fork), ["rev-parse", &pushed.branch]).unwrap();
    assert_eq!(there, git(&tree, ["rev-parse", "HEAD"]).unwrap());
}

#[tokio::test]
async fn a_deleted_thread_leaves_nothing_saved() {
    let its = a_thread();
    fs::write(its.habitat.runs_in().join("untracked"), "u").unwrap();
    assert!(its.is_put_away(OnUnsaved::Save).await);
    its.habitat.discard().await.unwrap();
    let saved = ["for-each-ref", "refs/meh", "refs/meh-uncommitted"];
    assert_eq!(git(&its.fixture.repo(), saved).unwrap(), "");
}
