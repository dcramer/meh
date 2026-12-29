use super::{Nobody, grounds, needs_a_sandbox};
use meh_daemon_common::{home::Home, internet::Internet};
use meh_proto::{id::ThreadId, profile::Harness};
use mehd::{
    git::command,
    habitat::{
        ExportError, ExportLimits, Habitat, LivesIn, NewTree, OnUnsaved, Repo, Repos, Worktree,
        sandbox::{Lodgers, NewSandbox, OnDevice, Sandbox, layout::SandboxLayout},
    },
    local_device::skills::skills_for,
    runner::{client::Runners, multi_runtime::MultiRuntime},
    worker::WorkerError,
};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};

struct OneProject {
    repo: PathBuf,
    turn: RwLock<()>,
    lives: OnceLock<(Worktree, LivesIn)>,
}

impl Repos for OneProject {
    fn repo_of(&self, _: ThreadId) -> Result<Repo<'_>, WorkerError> {
        let stays = self.turn.read().unwrap();
        Ok(Repo::while_it_stays(self.repo.clone(), stays))
    }
}

impl Lodgers for OneProject {
    fn lives_in(&self, _: ThreadId) -> Result<Option<(Worktree, LivesIn)>, String> {
        Ok(self.lives.get().cloned())
    }
}

fn git(at: &Path, args: &[&str]) -> String {
    let own = ["-c", "user.name=Ada", "-c", "user.email=ada@example.com"];
    let mut its = command();
    let done = its.args(own).args(args).current_dir(at).output();
    let done = done.unwrap();
    let why = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "git {args:?}: {why}");
    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

struct Life {
    _folder: meh_testing::TestDir,
    repo: PathBuf,
    multi_runtime: Arc<MultiRuntime>,
    sandbox: Sandbox,
}

const ON_GITHUB: &str = "https://github.com/acme/api.git";
const NOBODY_ANSWERS: &str = "http://127.0.0.1:1";

fn a_life() -> Life {
    let folder = meh_testing::TestDir::new();
    let (home, repo) = (Home(folder.to_path_buf()), folder.join("repo"));
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet", "-b", "main"]);
    fs::write(repo.join("readme"), "hello\n").unwrap();
    let left_out = ".env\n.agents/skills/local/\n";
    fs::write(repo.join(".gitignore"), left_out).unwrap();
    fs::write(repo.join(".worktreeinclude"), left_out).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "First"]);
    git(&repo, &["remote", "add", "origin", ON_GITHUB]);
    git(&repo, &["config", "http.proxy", NOBODY_ANSWERS]);
    git(&repo, &["config", "user.name", "Ada"]);
    git(&repo, &["config", "user.email", "ada@example.com"]);
    let store = home.stores().join("acme/api.git");
    let known = ["clone", "--quiet", "--bare", ".", store.to_str().unwrap()];
    git(&repo, &known);
    fs::write(repo.join(".env"), "PORT=1\n").unwrap();
    let local = repo.join(".agents/skills/local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("SKILL.md"), "Only here.").unwrap();

    let thread = ThreadId::made_at(1);
    let layout = SandboxLayout::for_thread(&home.rooms(), thread);
    let new = NewTree {
        repo: repo.clone(),
        root: home.worktrees(),
        title: "Fix race".to_owned(),
        from: "main".to_owned(),
    };
    fs::create_dir_all(&new.root).unwrap();
    let sandbox = NewSandbox {
        layout,
        stores: home.stores(),
        git_proxy: None,
    };
    let (tree, instance) = sandbox.create(&new).unwrap();
    let project = Arc::new(OneProject {
        repo: repo.clone(),
        turn: RwLock::default(),
        lives: OnceLock::from((tree.clone(), LivesIn::Sandbox(instance.clone()))),
    });
    let grounds = grounds(home.clone(), Internet::nowhere());
    let on_host = Runners::new(home.clone(), grounds.program.clone(), Arc::new(Nobody));
    let on_device = OnDevice::new(grounds, project.clone());
    let multi_runtime = MultiRuntime::new(on_host, Arc::new(on_device), Arc::new(Nobody));
    let sandbox = Sandbox {
        thread,
        repos: project,
        runtime: multi_runtime.runtime(),
        tree,
        instance,
    };
    Life {
        _folder: folder,
        repo,
        multi_runtime,
        sandbox,
    }
}

impl Life {
    async fn lists_skills(&self) -> Vec<String> {
        let materialized = meh_testing::TestDir::new();
        let habitat: &dyn Habitat = &self.sandbox;
        let its = habitat.for_agents().await.unwrap();
        its.put_in(&materialized.join("its")).unwrap();
        let skills = skills_for(Harness::Codex, &materialized.join("its"));
        skills.into_iter().map(|skill| skill.name).collect()
    }

    fn at(&self) -> PathBuf {
        self.sandbox.runs_in()
    }

    async fn remove_worktree(&self, on_unsaved: OnUnsaved) -> bool {
        let staged = self.sandbox.prepare_removal(on_unsaved).await.unwrap();
        staged.map(|staged| staged.delete().unwrap()).is_some()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sandboxed_thread_works_closes_idle_and_restores() {
    needs_a_sandbox().await;
    let its = a_life();
    let habitat: &dyn Habitat = &its.sandbox;
    assert!(habitat.is_untouched().await.unwrap());
    assert!(habitat.opened().is_err());
    let named = habitat.name_branch("Mend the race".to_owned()).await;
    let named = named.unwrap().unwrap();
    let id = &its.sandbox.tree.branch[.."meh/".len() + 7];
    assert_eq!(named, format!("{id}-mend-the-race"));
    let mut sandbox = its.sandbox.clone();
    sandbox.tree.branch = named.clone();
    let its = Life { sandbox, ..its };
    let habitat: &dyn Habitat = &its.sandbox;

    habitat.copy_included_files().await.unwrap();
    assert_eq!(
        fs::read_to_string(its.at().join(".env")).unwrap(),
        "PORT=1\n"
    );
    fs::write(its.at().join("fix"), "fixed\n").unwrap();
    habitat.commit_all("Fix it").await.unwrap();
    let head = habitat.thread_branch_tip_or_saved_head().await.unwrap();
    assert_eq!(git(&its.repo, &["show", &format!("{head}:fix")]), "fixed");
    assert_eq!(
        git(&its.repo, &["log", "-1", "--format=%s", &named]),
        "Fix it"
    );

    let secret = its._folder.join("secret");
    fs::write(&secret, "s").unwrap();
    symlink(&secret, its.at().join("planted")).unwrap();
    fs::create_dir(its.at().join("some")).unwrap();
    let exported = async |file: &str| {
        let limits = ExportLimits::file(1024);
        let exported = habitat.export_file(file.to_owned(), limits).await.unwrap();
        exported.map(|exported| {
            assert!(exported.is_copy());
            fs::read_to_string(exported.path()).unwrap()
        })
    };
    assert_eq!(exported("fix").await.unwrap(), "fixed\n");
    assert_eq!(exported("some").await, Err(ExportError::IsAFolder));
    for hidden in ["planted", secret.to_str().unwrap(), "none"] {
        assert_eq!(
            exported(hidden).await,
            Err(ExportError::IsMissing),
            "{hidden}"
        );
    }
    fs::remove_file(its.at().join("planted")).unwrap();
    meh_testing::write_stub_script(&its.at().join("some"), "tool", "echo runs");
    let app = habitat
        .export_file("some".to_owned(), ExportLimits::APP)
        .await;
    let app = app.unwrap().unwrap();
    let ran = std::process::Command::new(app.path().join("tool")).output();
    assert_eq!(ran.unwrap().stdout, b"runs\n");
    let its_copy = app.path().to_owned();
    drop(app);
    assert!(!its_copy.exists());
    fs::remove_dir_all(its.at().join("some")).unwrap();

    let ship = its.at().join(".agents/skills/ship");
    fs::create_dir_all(&ship).unwrap();
    fs::write(ship.join("SKILL.md"), "Ship it.").unwrap();
    symlink(&secret, ship.with_file_name("planted")).unwrap();
    habitat.commit_all("Ship").await.unwrap();
    assert_eq!(its.lists_skills().await, ["local", "ship"]);
    let head = habitat.thread_branch_tip_or_saved_head().await.unwrap();
    git(&its.repo, &["branch", "meh/other", &head]);
    habitat.import_branch("meh/other".to_owned()).await.unwrap();
    assert_eq!(git(&its.at(), &["rev-parse", "meh/other"]), {
        git(&its.repo, &["rev-parse", &head])
    });

    let runtime = its.multi_runtime.runtime();
    assert_eq!(runtime.running_sandboxes(), [its.sandbox.thread]);
    let worked_in = habitat.last_worked_in_ms().await.unwrap();
    assert!(habitat.close_if_idle().await.unwrap());
    assert!(runtime.running_sandboxes().is_empty());
    assert_eq!(habitat.last_worked_in_ms().await.unwrap(), worked_in);
    assert!(!habitat.is_untouched().await.unwrap());
    assert!(
        runtime.running_sandboxes().is_empty(),
        "asking didn't wake it"
    );
    fs::write(its.repo.join(".worktreeinclude"), "").unwrap();
    git(&its.repo, &["commit", "--quiet", "-am", "Copy nothing"]);
    assert_eq!(its.lists_skills().await, ["local", "ship"]);
    assert!(
        runtime.running_sandboxes().is_empty(),
        "listing didn't wake it"
    );
    assert!(!habitat.changes().await.unwrap().is_empty());
    assert_eq!(runtime.running_sandboxes(), [its.sandbox.thread]);

    assert!(habitat.close_if_idle().await.unwrap());
    let status = habitat.worktree_status().await.unwrap();
    assert!(status.can_remove_without_saving());
    assert!(
        runtime.running_sandboxes().is_empty(),
        "looking didn't wake it"
    );
    let run = its
        ._folder
        .join("rooms")
        .join(its.sandbox.thread.to_string())
        .join("out/run");
    assert!(!run.exists(), "a resting sandbox leaves no sockets");

    habitat.changes().await.unwrap();
    fs::write(its.at().join("half"), "done\n").unwrap();
    assert!(habitat.worktree_status().await.unwrap().unsaved.uncommitted);
    assert!(its.remove_worktree(OnUnsaved::Save).await);
    assert!(!its.at().exists());
    assert!(!habitat.has_nothing_saved().await.unwrap());
    assert!(habitat.needs_sandbox_restore());

    habitat.restore().await.unwrap();
    assert_eq!(fs::read_to_string(its.at().join("half")).unwrap(), "done\n");
    assert_eq!(fs::read_to_string(its.at().join("fix")).unwrap(), "fixed\n");

    fs::write(its.at().join("last"), "word\n").unwrap();
    habitat.commit_all("Last word").await.unwrap();
    habitat.discard(true).await.unwrap();
    let left = git(&its.repo, &["log", "-1", "--format=%s", &named]);
    assert_eq!(left, "Last word", "its commits outlive it");
    assert!(!its.at().exists());
    assert_eq!(fs::read_dir(its._folder.join("rooms")).unwrap().count(), 0);
    its.multi_runtime.shutdown_all().await;
}
