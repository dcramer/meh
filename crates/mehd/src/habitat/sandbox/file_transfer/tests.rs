use super::{
    super::fixture::{MockSandboxRuntime, Project},
    *,
};
use crate::habitat::{
    Habitat as _, Repo, RepoLookup, SandboxInstance, sandbox::layout::SandboxLayout,
};
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt as _, sync::Arc};

struct Nowhere;

impl RepoLookup for Nowhere {
    fn repo_for(&self, _: ThreadId) -> Result<Repo<'_>, WorkerError> {
        unreachable!()
    }
}

struct Life {
    _project: Project,
    sandbox: Sandbox,
}

impl Life {
    fn with(is_older: bool, mutate_listing: impl Fn(&mut Value) + Send + Sync + 'static) -> Self {
        let project = Project::new();
        let tree = project.create_sandbox("app", "main").tree;
        let app = tree.path.join("Toy.app");
        fs::create_dir_all(app.join("Frameworks")).unwrap();
        fs::write(app.join("Toy"), "runs").unwrap();
        fs::set_permissions(app.join("Toy"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(app.join("Frameworks/Kit"), "helps").unwrap();
        let thread = ThreadId::made_at(1);
        let mutate_listing = Box::new(mutate_listing);
        let sandbox = Sandbox {
            thread,
            repos: Arc::new(Nowhere),
            runtime: Arc::new(MockSandboxRuntime {
                is_older,
                mutate_listing,
            }),
            tree,
            instance: SandboxInstance {
                layout: SandboxLayout::for_thread(&project.fixture.dir.join("sandboxes"), thread),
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
            .export_file(path.to_owned(), limits)
            .await
            .unwrap()
    }

    fn left(&self) -> usize {
        let exported = fs::read_dir(self.sandbox.instance.layout.exports_dir());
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
    assert_eq!(modes, [FILE_MODE_RWX, FILE_MODE_RW]);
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
    let too_big = ExportError::TooLarge { bytes: 9, limit: 8 };
    for (path, limits, why) in [
        ("none", ExportLimits::APP, ExportError::NotFound),
        ("Toy.app", A_FILE, ExportError::IsDirectory),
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
        assert_eq!(why, ExportError::UnsupportedEntry { name });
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
    assert_eq!(why, ExportError::NotRegularFile);

    let its = Life::with(false, |said| {
        said["Ok"]["entries"][0]["kind"]["file"]["mark"]["bytes"] = json!(3);
    });
    let why = its.takes("Toy.app/Toy", A_FILE).await.unwrap_err();
    assert_eq!(why, ExportError::Changed);
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn an_older_room_waits_until_it_rests() {
    let its = Life::with(true, |_| {});
    for (path, limits) in [
        ("Toy.app/Toy", A_FILE),
        ("Toy.app", ExportLimits::APP),
        ("none", A_FILE),
    ] {
        assert_eq!(
            its.takes(path, limits).await.unwrap_err(),
            ExportError::RunnerOutdated,
            "{path}"
        );
    }
    assert_eq!(its.left(), 0);
}

#[tokio::test]
async fn home_paths_expand_in_the_room_and_secrets_and_agent_state_are_refused() {
    let its = Life::new();
    let home = its.sandbox.instance.layout.home_dir();
    fs::create_dir_all(home.join(".local/share")).unwrap();
    fs::write(home.join(".local/share/report.md"), "ok").unwrap();
    fs::create_dir_all(its.sandbox.instance.layout.agent_dir()).unwrap();
    fs::write(
        its.sandbox.instance.layout.agent_dir().join("state"),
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
        ExportError::SecretPath
    );
    assert_eq!(
        its.takes(&secrets.join("KEY").display().to_string(), limits.clone())
            .await
            .unwrap_err(),
        ExportError::SecretPath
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
        ExportError::SecretPath
    );

    let sign_ins = its._project.fixture.dir.join("accounts/sandboxes");
    let creds = sign_ins.join("profile-1/.credentials.json");
    fs::create_dir_all(creds.parent().unwrap()).unwrap();
    fs::write(&creds, "oauth-token").unwrap();
    let mut sign_in_limits = A_FILE;
    sign_in_limits.sandbox_sign_ins = Some(sign_ins);
    assert_eq!(
        its.takes(&creds.display().to_string(), sign_in_limits)
            .await
            .unwrap_err(),
        ExportError::SecretPath
    );

    let real_rooms = its._project.fixture.dir.join("real-rooms");
    let link_rooms = its._project.fixture.dir.join("link-rooms");
    fs::create_dir_all(&real_rooms).unwrap();
    std::os::unix::fs::symlink(&real_rooms, &link_rooms).unwrap();
    let mut symlinked = Life::new();
    symlinked.sandbox.instance.layout =
        SandboxLayout::for_thread(&link_rooms, symlinked.sandbox.thread);
    fs::create_dir_all(symlinked.sandbox.instance.layout.agent_dir()).unwrap();
    fs::write(
        symlinked.sandbox.instance.layout.agent_dir().join("token"),
        "secret",
    )
    .unwrap();
    assert_eq!(
        symlinked.takes("~/agent/token", A_FILE).await.unwrap_err(),
        ExportError::SecretPath
    );
}

#[tokio::test]
async fn declared_agent_artifacts_export_from_sandbox_while_hidden_and_symlinks_stay_refused() {
    let its = Life::new();
    let agent = its.sandbox.instance.layout.agent_dir();
    let plans = agent.join("plans");
    let memory = agent.join("projects/my-repo/memory");
    let hidden_plans = plans.join(".system_generated");
    let hidden_proj = agent.join("projects/.hidden/memory");
    let sign_ins = its._project.fixture.dir.join("accounts/sandboxes");
    let creds = sign_ins.join("p1/.credentials.json");
    for dir in [&plans, &memory, &hidden_plans, &hidden_proj] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::create_dir_all(creds.parent().unwrap()).unwrap();
    fs::write(plans.join("spec.md"), "# Spec").unwrap();
    fs::write(memory.join("MEMORY.md"), "# Mem").unwrap();
    fs::write(agent.join("projects/my-repo/session.jsonl"), "log").unwrap();
    fs::write(agent.join("state"), "private").unwrap();
    fs::write(hidden_plans.join("out.txt"), "internal").unwrap();
    fs::write(plans.join(".secret"), "dotfile").unwrap();
    fs::write(hidden_proj.join("note.md"), "hidden-proj").unwrap();
    fs::write(&creds, "oauth-token").unwrap();
    let ordinary = its
        .sandbox
        .instance
        .layout
        .home_dir()
        .join(".local/share/ordinary.txt");
    fs::create_dir_all(ordinary.parent().unwrap()).unwrap();
    fs::write(&ordinary, "outside-agent").unwrap();
    let big_transcript = agent.join("projects/my-repo/big_session.jsonl");
    fs::write(&big_transcript, vec![b'x'; 256]).unwrap();
    std::os::unix::fs::symlink(agent.join("state"), plans.join("escape_state.md")).unwrap();
    std::os::unix::fs::symlink(&creds, plans.join("escape_creds.md")).unwrap();
    std::os::unix::fs::symlink(&ordinary, plans.join("escape_ordinary.md")).unwrap();

    let mut limits = A_FILE;
    limits.sandbox_sign_ins = Some(sign_ins);
    limits.artifact_folders = vec!["plans".into(), "projects/*/memory".into()];

    let spec = its
        .takes("~/agent/plans/spec.md", limits.clone())
        .await
        .unwrap();
    assert_eq!(fs::read(spec.path()).unwrap(), b"# Spec");
    drop(spec);

    let mem = its
        .takes("~/agent/projects/my-repo/memory/MEMORY.md", limits.clone())
        .await
        .unwrap();
    assert_eq!(fs::read(mem.path()).unwrap(), b"# Mem");
    drop(mem);

    for denied in [
        "~/agent/projects/my-repo/session.jsonl",
        "~/agent/projects/my-repo/big_session.jsonl",
        "~/agent/state",
        "~/agent/plans/.system_generated/out.txt",
        "~/agent/plans/.secret",
        "~/agent/projects/.hidden/memory/note.md",
        "~/agent/plans/escape_state.md",
        "~/agent/plans/escape_creds.md",
        "~/agent/plans/escape_ordinary.md",
    ] {
        assert_eq!(
            its.takes(denied, limits.clone()).await.unwrap_err(),
            ExportError::SecretPath,
            "{denied}"
        );
    }

    let mut dir_limits = ExportLimits::APP;
    dir_limits.artifact_folders = limits.artifact_folders.clone();
    assert_eq!(
        its.takes("~/agent/projects/my-repo/memory", dir_limits)
            .await
            .unwrap_err(),
        ExportError::SecretPath
    );

    let older = Life::with(true, |_| {});
    assert_eq!(
        older
            .takes("~/agent/plans/spec.md", limits.clone())
            .await
            .unwrap_err(),
        ExportError::RunnerOutdated
    );

    let real_rooms = its._project.fixture.dir.join("real-art-rooms");
    let link_rooms = its._project.fixture.dir.join("link-art-rooms");
    fs::create_dir_all(&real_rooms).unwrap();
    std::os::unix::fs::symlink(&real_rooms, &link_rooms).unwrap();
    let mut symlinked = Life::new();
    symlinked.sandbox.instance.layout =
        SandboxLayout::for_thread(&link_rooms, symlinked.sandbox.thread);
    let sym_plans = symlinked.sandbox.instance.layout.agent_dir().join("plans");
    fs::create_dir_all(&sym_plans).unwrap();
    fs::write(sym_plans.join("ok.md"), "symlink-home-ok").unwrap();
    let exported = symlinked
        .takes("~/agent/plans/ok.md", limits)
        .await
        .unwrap();
    assert_eq!(fs::read(exported.path()).unwrap(), b"symlink-home-ok");
}
