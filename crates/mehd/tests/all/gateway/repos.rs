use super::{adding::uses, *};
use meh_link::api::{
    devices::UseCloneFolder,
    projects::{ProjectFolder, UseProjectFolder},
};
use std::path::{Path, PathBuf};

struct Repos {
    r: Remote,
    first: ThreadId,
}

impl Repos {
    async fn new() -> Self {
        let net = Net::new().await;
        let remote = net.repository().display().to_string();
        let r = remote_of(net, Some(remote)).await;
        let mut news = r.app.follow(FollowNews::OURS).await.unwrap();
        let mut index = Index::default();
        let online = |index: &Index| index.workers.get(&r.worker).is_some_and(|w| w.online);
        until(&mut news, &mut index, online).await;
        finds_accounts(&r.app, r.worker).await;
        let signed_in = |index: &Index| {
            index.workers[&r.worker]
                .agents
                .profiles
                .contains(&r.profile)
        };
        until(&mut news, &mut index, signed_in).await;
        let first = r.start("one").await;
        uses(&r, r.project).await;
        Self { r, first }
    }

    fn dir(&self, path: &str) -> PathBuf {
        let top = self.r.net.dir.canonicalize().unwrap();
        top.join(path)
    }

    async fn clones_to(&self, folder: &Path, move_repos: bool) -> Result<String, ClientError> {
        let folder = Some(folder.display().to_string());
        let device = self.r.worker;
        let asked = UseCloneFolder {
            device,
            folder,
            move_repos,
        };
        self.r.app.ask(asked).await
    }

    async fn uses(&self, path: Option<&Path>, move_repo: bool) -> Result<String, ClientError> {
        let asked = UseProjectFolder {
            project: self.r.project,
            device: self.r.worker,
            path: path.map(|path| path.display().to_string()),
            move_repo,
        };
        self.r.app.ask(asked).await
    }

    async fn is_shown_at(&self, path: &Path, moves_to: Option<&Path>) {
        let its = || async {
            let there = self.r.net.gateway.index().workers[&self.r.worker].clone();
            there.projects.folders.get(&self.r.project).cloned()
        };
        let shown = |path: &Path| path.display().to_string();
        let is_it = |its: &Option<ProjectFolder>| {
            let its = its.as_ref();
            its.is_some_and(|its| its.shown == shown(path) && its.moves_to == moves_to.map(shown))
        };
        meh_testing::until(its, is_it).await;
    }

    fn repo_of(&self, thread: ThreadId) -> PathBuf {
        let local = self.r.outpost.worker().local(thread).unwrap();
        let habitat = self.r.outpost.worker().habitat(thread).unwrap();
        git(&habitat.runs_in(), "status --porcelain");
        local.repo.canonicalize().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn repos_come_along_to_a_new_folder_for_clones() {
    let repos = Repos::new().await;
    let (old, new) = (repos.dir("gpu-01/repositories"), repos.dir("code"));
    assert_eq!(repos.repo_of(repos.first), old.join("repo"));

    std::fs::create_dir_all(new.join("repo/notes")).unwrap();
    let why = repos.clones_to(&new, true).await.unwrap_err().to_string();
    assert!(why.contains("something at that path already"), "{why}");
    repos.is_shown_at(&old.join("repo"), None).await;
    std::fs::remove_dir_all(new.join("repo")).unwrap();

    for _ in ["once", "again"] {
        repos.clones_to(&new, true).await.unwrap();
    }
    repos.is_shown_at(&new.join("repo"), None).await;
    assert!(!old.join("repo").exists());
    assert_eq!(repos.repo_of(repos.first), new.join("repo"));
    for parent in [None, Some(repos.first)] {
        let next = repos.r.start_below(parent, "two").await;
        assert_eq!(repos.repo_of(next), new.join("repo"));
    }

    let third = repos.dir("third");
    repos.clones_to(&third, false).await.unwrap();
    repos.is_shown_at(&new.join("repo"), Some(&third)).await;
    repos.uses(None, true).await.unwrap();
    repos.is_shown_at(&third.join("repo"), None).await;
    assert_eq!(repos.repo_of(repos.first), third.join("repo"));
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_stay_with_their_repo_when_a_project_gets_another() {
    let repos = Repos::new().await;
    let (old, new) = (repos.dir("gpu-01/repositories/repo"), repos.dir("work/api"));
    let tree = repos
        .r
        .outpost
        .worker()
        .habitat(repos.first)
        .unwrap()
        .runs_in();
    git(
        &tree,
        "-c user.name=T -c user.email=t@e.co commit -q --allow-empty -m its-own",
    );
    repos.uses(Some(&new), false).await.unwrap();
    repos.is_shown_at(&new, None).await;
    assert_eq!(repos.repo_of(repos.first), old);
    let below = repos.r.start_below(Some(repos.first), "two").await;
    assert_eq!(repos.repo_of(below), old);
    let next = repos.r.start("three").await;
    assert_eq!(repos.repo_of(next), new);

    repos.uses(Some(&old), false).await.unwrap();
    repos.is_shown_at(&old, None).await;
    let other = repos.dir("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, "init -q");
    let why = repos.uses(Some(&other), false).await.unwrap_err();
    assert!(why.to_string().contains("isn't api"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repo_moved_by_hand_is_found_with_its_threads() {
    let repos = Repos::new().await;
    let (old, new) = (repos.dir("gpu-01/repositories/repo"), repos.dir("code"));
    repos.clones_to(&new, false).await.unwrap();
    std::fs::rename(&old, new.join("mine")).unwrap();
    let next = repos.r.start("two").await;
    for thread in [repos.first, next] {
        assert_eq!(repos.repo_of(thread), new.join("mine"));
    }
    repos.is_shown_at(&new.join("mine"), None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_was_cut_off_is_finished_at_the_next_start() {
    let repos = Repos::new().await;
    let (old, new) = (repos.dir("gpu-01/repositories/repo"), repos.dir("moved"));
    let worker = repos.r.outpost.worker();
    worker
        .set_setting("repo-moving", &Some((&old, &new)))
        .unwrap();
    std::fs::rename(&old, &new).unwrap();
    repos.r.goes().await;
    let outpost = repos.r.comes_back();
    let local = outpost.worker().local(repos.first).unwrap();
    assert_eq!(local.repo, new);
    let habitat = outpost.worker().habitat(repos.first).unwrap();
    git(&habitat.runs_in(), "status --porcelain");
    repos.is_shown_at(&new, None).await;
}
