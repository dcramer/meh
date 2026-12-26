use super::{
    super::fixture::{Inhabited, Project},
    *,
};
use crate::habitat::{Habitat as _, Repo, Repos, SandboxInstance, sandbox::layout::SandboxLayout};
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt as _, sync::Arc};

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
            instance: SandboxInstance {
                room: SandboxLayout::for_thread(&project.fixture.dir.join("rooms"), thread),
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

    async fn takes(&self, path: &str, limits: ExportLimits) -> Result<ExportedFile, ExportError> {
        self.sandbox
            .take_out(path.to_owned(), limits)
            .await
            .unwrap()
    }

    fn left(&self) -> usize {
        let exported = fs::read_dir(self.sandbox.instance.room.exports_dir());
        exported.map_or(0, Iterator::count)
    }
}

const A_FILE: ExportLimits = ExportLimits::file(100);

#[tokio::test]
async fn an_app_is_copied_out_whole_and_goes_when_its_been_used() {
    let its = Life::new();
    let exported = its.takes("Toy.app", ExportLimits::APP).await.unwrap();
    let app = exported.path().to_owned();
    assert!(exported.is_copy() && app.ends_with("Toy.app"));
    assert!(!app.starts_with(&its.sandbox.tree.path));
    let mode = |name: &str| app.join(name).metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(fs::read(app.join("Toy")).unwrap(), b"runs");
    assert_eq!(fs::read(app.join("Frameworks/Kit")).unwrap(), b"helps");
    let modes = ["Toy", "Frameworks/Kit"].map(mode);
    assert_eq!(modes, [ONLY_YOU_EXECUTE, ONLY_YOU]);
    drop(exported);
    assert!(!app.exists());
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn what_cant_be_taken_says_why_and_leaves_nothing() {
    let its = Life::new();
    let small = |allow_directory| ExportLimits {
        allow_directory,
        max_bytes: 8,
        ..ExportLimits::APP
    };
    let too_big = ExportError::IsTooBig { bytes: 9, most: 8 };
    for (path, limits, why) in [
        ("none", ExportLimits::APP, ExportError::IsMissing),
        ("Toy.app", A_FILE, ExportError::IsAFolder),
        ("Toy.app", small(true), too_big),
    ] {
        assert_eq!(its.takes(path, limits).await.unwrap_err(), why, "{path}");
    }
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn a_room_cant_make_mehd_write_anywhere_else() {
    let named =
        |name: &'static str| move |said: &mut Value| said["Ok"]["entries"][1]["name"] = json!(name);
    for name in ["../out", "/tmp/out", "Toy.app/../../out", "", "toy.APP"] {
        let its = Life::with(false, named(name));
        let why = its.takes("Toy.app", ExportLimits::APP).await.unwrap_err();
        let name = name.to_owned();
        assert_eq!(why, ExportError::Holds { name });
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
    assert_eq!(why, ExportError::IsNoFile);

    let its = Life::with(false, |said| {
        said["Ok"]["entries"][0]["kind"]["file"]["mark"]["bytes"] = json!(3);
    });
    let why = its.takes("Toy.app/Toy", A_FILE).await.unwrap_err();
    assert_eq!(why, ExportError::Changed);
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn an_older_room_gives_a_file_and_an_app_waits_until_it_rests() {
    let its = Life::with(true, |_| {});
    let exported = its.takes("Toy.app/Toy", A_FILE).await.unwrap();
    assert!(exported.is_copy());
    assert_eq!(fs::read(exported.path()).unwrap(), b"runs");
    drop(exported);
    for (path, limits, why) in [
        ("Toy.app", ExportLimits::APP, ExportError::WaitsForRest),
        ("Toy.app", A_FILE, ExportError::IsAFolder),
        ("none", A_FILE, ExportError::IsMissing),
    ] {
        assert_eq!(its.takes(path, limits).await.unwrap_err(), why, "{path}");
    }
    let tiny = its.takes("Toy.app/Toy", ExportLimits::file(3)).await;
    assert_eq!(
        tiny.unwrap_err(),
        ExportError::IsTooBig { bytes: 4, most: 3 }
    );
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn home_paths_expand_in_the_room_and_secrets_and_agent_state_are_refused() {
    let its = Life::new();
    let home = its.sandbox.instance.room.home_dir();
    fs::create_dir_all(home.join(".local/share")).unwrap();
    fs::write(home.join(".local/share/report.md"), "ok").unwrap();
    fs::create_dir_all(its.sandbox.instance.room.agent_dir()).unwrap();
    fs::write(
        its.sandbox.instance.room.agent_dir().join("state"),
        "private",
    )
    .unwrap();
    let files_root = its._project.fixture.dir.join("files");
    let secrets = files_root
        .join(its.sandbox.thread.to_string())
        .join("secrets");
    fs::create_dir_all(&secrets).unwrap();
    fs::write(secrets.join("KEY"), "shh").unwrap();

    let mut limits = A_FILE;
    limits.files_root = Some(files_root.clone());
    let exported = its
        .takes("~/.local/share/report.md", limits.clone())
        .await
        .unwrap();
    assert_eq!(fs::read(exported.path()).unwrap(), b"ok");
    drop(exported);

    assert_eq!(
        its.takes("~/agent/state", limits.clone())
            .await
            .unwrap_err(),
        ExportError::IsASecret
    );
    assert_eq!(
        its.takes(&secrets.join("KEY").display().to_string(), limits.clone())
            .await
            .unwrap_err(),
        ExportError::IsASecret
    );

    let mut folder_limits = ExportLimits::APP;
    folder_limits.files_root = Some(files_root.clone());
    assert_eq!(
        its.takes(
            &files_root
                .join(its.sandbox.thread.to_string())
                .display()
                .to_string(),
            folder_limits
        )
        .await
        .unwrap_err(),
        ExportError::IsASecret
    );

    let older = Life::with(true, |_| {});
    let older_files = older._project.fixture.dir.join("files");
    let older_secrets = older_files
        .join(older.sandbox.thread.to_string())
        .join("secrets");
    fs::create_dir_all(&older_secrets).unwrap();
    let mut older_limits = A_FILE;
    older_limits.files_root = Some(older_files);
    assert_eq!(
        older.takes("Toy.app/Toy", older_limits).await.unwrap_err(),
        ExportError::WaitsForRest
    );
}
