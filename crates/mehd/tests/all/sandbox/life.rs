use super::{Nobody, grounds, may_make_one};
use meh_proto::{id::ThreadId, profile::Harness};
use mehd::{
    desk::skills::skills_for,
    git::command,
    habitat::{
        Habitat, LivesIn, NewTree, NotTaken, OnUnsaved, Repo, Repos, Wants, Worktree,
        sandbox::{Lodgers, NewSandbox, OnDevice, Sandbox, room::Room},
    },
    home::Home,
    internet::Internet,
    runner::{client::Runners, everywhere::Everywhere},
    worker::WorkerError,
};
use std::{
    fs::{self, Permissions},
    os::unix::fs::{PermissionsExt as _, symlink},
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
    _folder: meh_testing::Folder,
    repo: PathBuf,
    everywhere: Arc<Everywhere>,
    sandbox: Sandbox,
}

const ON_GITHUB: &str = "https://github.com/acme/api.git";
const NOBODY_ANSWERS: &str = "http://127.0.0.1:1";

fn a_life() -> Life {
    let folder = meh_testing::Folder::new();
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
    let room = Room::of(&home.rooms(), thread);
    let new = NewTree {
        repo: repo.clone(),
        root: home.worktrees(),
        title: "Fix race".to_owned(),
        from: "main".to_owned(),
    };
    fs::create_dir_all(&new.root).unwrap();
    let sandbox = NewSandbox {
        room,
        stores: home.stores(),
        passage: None,
    };
    let (tree, lodging) = sandbox.make(&new).unwrap();
    let project = Arc::new(OneProject {
        repo: repo.clone(),
        turn: RwLock::default(),
        lives: OnceLock::from((tree.clone(), LivesIn::Sandbox(lodging.clone()))),
    });
    let grounds = grounds(home.clone(), Internet::nowhere());
    let on_host = Runners::new(home.clone(), grounds.program.clone(), Arc::new(Nobody));
    let on_device = OnDevice::new(grounds, project.clone());
    let everywhere = Everywhere::new(on_host, Arc::new(on_device), Arc::new(Nobody));
    let sandbox = Sandbox {
        thread,
        repos: project,
        runtime: everywhere.runtime(),
        tree,
        lodging,
    };
    Life {
        _folder: folder,
        repo,
        everywhere,
        sandbox,
    }
}

impl Life {
    async fn lists_skills(&self) -> Vec<String> {
        let laid_out = meh_testing::Folder::new();
        let habitat: &dyn Habitat = &self.sandbox;
        let its = habitat.for_agents().await.unwrap();
        its.put_in(&laid_out.join("its")).unwrap();
        let skills = skills_for(Harness::Codex, &laid_out.join("its"));
        skills.into_iter().map(|skill| skill.name).collect()
    }

    fn at(&self) -> PathBuf {
        self.sandbox.runs_in()
    }

    async fn is_put_away(&self, on_unsaved: OnUnsaved) -> bool {
        let leaving = self.sandbox.put_away(on_unsaved).await.unwrap();
        leaving.map(|leaving| leaving.delete().unwrap()).is_some()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sandboxed_thread_works_rests_and_comes_back() {
    if !may_make_one().await {
        return;
    }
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

    habitat.copy_in().await.unwrap();
    assert_eq!(
        fs::read_to_string(its.at().join(".env")).unwrap(),
        "PORT=1\n"
    );
    fs::write(its.at().join("fix"), "fixed\n").unwrap();
    habitat.commit_all("Fix it").await.unwrap();
    let home = habitat.comes_back_at().await.unwrap();
    assert_eq!(git(&its.repo, &["show", &format!("{home}:fix")]), "fixed");
    assert_eq!(
        git(&its.repo, &["log", "-1", "--format=%s", &named]),
        "Fix it"
    );

    let secret = its._folder.join("secret");
    fs::write(&secret, "s").unwrap();
    symlink(&secret, its.at().join("planted")).unwrap();
    fs::create_dir(its.at().join("some")).unwrap();
    let taken = async |file: &str| {
        let wants = Wants::a_file(1024);
        let taken = habitat.take_out(file.to_owned(), wants).await.unwrap();
        taken.map(|taken| {
            assert!(taken.is_a_copy());
            fs::read_to_string(taken.path()).unwrap()
        })
    };
    assert_eq!(taken("fix").await.unwrap(), "fixed\n");
    assert_eq!(taken("some").await, Err(NotTaken::IsAFolder));
    for hidden in ["planted", secret.to_str().unwrap(), "none"] {
        assert_eq!(taken(hidden).await, Err(NotTaken::IsMissing), "{hidden}");
    }
    fs::remove_file(its.at().join("planted")).unwrap();
    let tool = its.at().join("some/tool");
    fs::write(&tool, "#!/bin/sh\necho runs").unwrap();
    fs::set_permissions(&tool, Permissions::from_mode(0o755)).unwrap();
    let app = habitat.take_out("some".to_owned(), Wants::AN_APP).await;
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
    let home = habitat.comes_back_at().await.unwrap();
    git(&its.repo, &["branch", "meh/other", &home]);
    habitat.hears_of("meh/other".to_owned()).await.unwrap();
    assert_eq!(git(&its.at(), &["rev-parse", "meh/other"]), {
        git(&its.repo, &["rev-parse", &home])
    });

    let runtime = its.everywhere.runtime();
    assert_eq!(runtime.rooms_awake(), [its.sandbox.thread]);
    let worked_in = habitat.last_worked_in_ms().await.unwrap();
    assert!(habitat.rests().await.unwrap());
    assert!(runtime.rooms_awake().is_empty());
    assert_eq!(habitat.last_worked_in_ms().await.unwrap(), worked_in);
    assert!(!habitat.is_untouched().await.unwrap());
    assert!(runtime.rooms_awake().is_empty(), "asking didn't wake it");
    fs::write(its.repo.join(".worktreeinclude"), "").unwrap();
    git(&its.repo, &["commit", "--quiet", "-am", "Copy nothing"]);
    assert_eq!(its.lists_skills().await, ["local", "ship"]);
    assert!(runtime.rooms_awake().is_empty(), "listing didn't wake it");
    assert!(!habitat.changes().await.unwrap().is_empty());
    assert_eq!(runtime.rooms_awake(), [its.sandbox.thread]);

    assert!(habitat.rests().await.unwrap());
    let look = habitat.look().await.unwrap();
    assert!(look.loses_nothing());
    assert!(runtime.rooms_awake().is_empty(), "looking didn't wake it");
    let run = its
        ._folder
        .join("rooms")
        .join(its.sandbox.thread.to_string())
        .join("out/run");
    assert!(!run.exists(), "a resting sandbox leaves no sockets");

    habitat.changes().await.unwrap();
    fs::write(its.at().join("half"), "done\n").unwrap();
    assert!(habitat.look().await.unwrap().unsaved.uncommitted);
    assert!(its.is_put_away(OnUnsaved::Save).await);
    assert!(!its.at().exists());
    assert!(!habitat.has_nothing_saved().await.unwrap());
    assert!(habitat.is_away());

    habitat.restore().await.unwrap();
    assert_eq!(fs::read_to_string(its.at().join("half")).unwrap(), "done\n");
    assert_eq!(fs::read_to_string(its.at().join("fix")).unwrap(), "fixed\n");

    fs::write(its.at().join("last"), "word\n").unwrap();
    habitat.commit_all("Last word").await.unwrap();
    habitat.discard().await.unwrap();
    let left = git(&its.repo, &["log", "-1", "--format=%s", &named]);
    assert_eq!(left, "Last word", "its commits outlive it");
    assert!(!its.at().exists());
    assert_eq!(fs::read_dir(its._folder.join("rooms")).unwrap().count(), 0);
    its.everywhere.shutdown_all().await;
}
