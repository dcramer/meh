use super::{super::fixture::Project, *};
use crate::{
    adapter::Reply,
    habitat::{
        Habitat as _, Lodging, Repo, Repos,
        sandbox::{Asked, room::Room},
    },
    runner::{ProgramMatch, RunningScript, Runtime, StartResult, StartScript, StartSession, Uses},
};
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt as _, sync::Arc};

type Lies = Box<dyn Fn(&mut Value) + Send + Sync>;

struct Inhabited {
    is_older: bool,
    lies: Lies,
}

impl Runtime for Inhabited {
    fn start_session(&self, _: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        unreachable!()
    }
    fn start_script(&self, _: StartScript) -> Reply<'_, RunningScript> {
        unreachable!()
    }
    fn stop_processes<'a>(&'a self, _: &'a [ThreadId], _: Option<ProgramMatch>) -> Reply<'a, ()> {
        unreachable!()
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }
    fn uses(&self) -> Reply<'_, Uses> {
        unreachable!()
    }
    fn ask_room(&self, _: ThreadId, asked: Asked) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async move {
            let is_listing = matches!(asked.what, Inside::List { .. });
            if self.is_older && is_listing {
                return Err(NoAnswer::IsOlder);
            }
            let mut said = asked.answer().map_err(|error| error.to_string())?;
            if is_listing {
                (self.lies)(&mut said);
            }
            Ok(said)
        })
    }
}

struct Nowhere;

impl Repos for Nowhere {
    fn repo_of(&self, _: ThreadId) -> Result<Repo<'_>, WorkerError> {
        unreachable!()
    }
}

struct Life {
    _project: Project,
    sandbox: Sandbox,
}

impl Life {
    fn with(is_older: bool, lies: impl Fn(&mut Value) + Send + Sync + 'static) -> Self {
        let project = Project::new();
        let tree = project.room("app", "main").tree;
        let app = tree.path.join("Toy.app");
        fs::create_dir_all(app.join("Frameworks")).unwrap();
        fs::write(app.join("Toy"), "runs").unwrap();
        fs::set_permissions(app.join("Toy"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(app.join("Frameworks/Kit"), "helps").unwrap();
        let thread = ThreadId::made_at(1);
        let lies = Box::new(lies);
        let sandbox = Sandbox {
            thread,
            repos: Arc::new(Nowhere),
            runtime: Arc::new(Inhabited { is_older, lies }),
            tree,
            lodging: Lodging {
                room: Room::of(&project.fixture.dir.join("rooms"), thread),
                store: project.store.clone(),
                repository: "acme/api".to_owned(),
            },
        };
        Self {
            _project: project,
            sandbox,
        }
    }

    fn new() -> Self {
        Self::with(false, |_| {})
    }

    async fn takes(&self, path: &str, wants: Wants) -> Result<Taken, NotTaken> {
        self.sandbox.take_out(path.to_owned(), wants).await.unwrap()
    }

    fn left(&self) -> usize {
        let taken = fs::read_dir(self.sandbox.lodging.room.taken());
        taken.map_or(0, Iterator::count)
    }
}

const A_FILE: Wants = Wants::a_file(100);

#[tokio::test]
async fn an_app_is_copied_out_whole_and_goes_when_its_been_used() {
    let its = Life::new();
    let taken = its.takes("Toy.app", Wants::AN_APP).await.unwrap();
    let app = taken.path().to_owned();
    assert!(taken.is_a_copy() && app.ends_with("Toy.app"));
    assert!(!app.starts_with(&its.sandbox.tree.path));
    let mode = |name: &str| app.join(name).metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(fs::read(app.join("Toy")).unwrap(), b"runs");
    assert_eq!(fs::read(app.join("Frameworks/Kit")).unwrap(), b"helps");
    let modes = ["Toy", "Frameworks/Kit"].map(mode);
    assert_eq!(modes, [ONLY_YOU_EXECUTE, ONLY_YOU]);
    drop(taken);
    assert!(!app.exists());
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn what_cant_be_taken_says_why_and_leaves_nothing() {
    let its = Life::new();
    let small = |may_be_a_folder| Wants {
        may_be_a_folder,
        most_bytes: 8,
    };
    let too_big = NotTaken::IsTooBig { bytes: 9, most: 8 };
    for (path, wants, why) in [
        ("none", Wants::AN_APP, NotTaken::IsMissing),
        ("Toy.app", A_FILE, NotTaken::IsAFolder),
        ("Toy.app", small(true), too_big),
    ] {
        assert_eq!(its.takes(path, wants).await.unwrap_err(), why, "{path}");
    }
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn a_room_cant_make_mehd_write_anywhere_else() {
    let named =
        |name: &'static str| move |said: &mut Value| said["Ok"]["entries"][1]["name"] = json!(name);
    for name in ["../out", "/tmp/out", "Toy.app/../../out", "", "toy.APP"] {
        let its = Life::with(false, named(name));
        let why = its.takes("Toy.app", Wants::AN_APP).await.unwrap_err();
        let name = name.to_owned();
        assert_eq!(why, NotTaken::Holds { name });
        assert_eq!(its.left(), 0);
    }
}

#[tokio::test]
async fn a_room_cant_send_more_or_other_than_it_listed() {
    let is_one_file = |said: &mut Value| {
        let entries = said["Ok"]["entries"].as_array_mut().unwrap();
        entries.push(entries[0].clone());
        entries[1]["name"] = json!("other");
    };
    let its = Life::with(false, is_one_file);
    let why = its.takes("Toy.app/Toy", A_FILE).await.unwrap_err();
    assert_eq!(why, NotTaken::IsNoFile);

    let its = Life::with(false, |said| {
        said["Ok"]["entries"][0]["kind"]["file"]["mark"]["bytes"] = json!(3);
    });
    let why = its.takes("Toy.app/Toy", A_FILE).await.unwrap_err();
    assert_eq!(why, NotTaken::Changed);
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn an_older_room_gives_a_file_and_an_app_waits_until_it_rests() {
    let its = Life::with(true, |_| {});
    let taken = its.takes("Toy.app/Toy", A_FILE).await.unwrap();
    assert!(taken.is_a_copy());
    assert_eq!(fs::read(taken.path()).unwrap(), b"runs");
    drop(taken);
    for (path, wants, why) in [
        ("Toy.app", Wants::AN_APP, NotTaken::WaitsForRest),
        ("Toy.app", A_FILE, NotTaken::IsAFolder),
        ("none", A_FILE, NotTaken::IsMissing),
    ] {
        assert_eq!(its.takes(path, wants).await.unwrap_err(), why, "{path}");
    }
    let tiny = its.takes("Toy.app/Toy", Wants::a_file(3)).await;
    assert_eq!(tiny.unwrap_err(), NotTaken::IsTooBig { bytes: 4, most: 3 });
    assert_eq!(its.left(), 0);
}
