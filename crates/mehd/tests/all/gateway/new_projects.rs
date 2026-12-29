use super::{
    adding::{ByHand, uses},
    *,
};
use meh_link::{
    api::{
        GatewayRequest, ProjectsThere, Report, Unstarted, WorkerInfo,
        projects::{
            AddProject, AddProjectFrom, GetProjectOffers, GetUnstarted, LookIn, StartProject,
            UseProjectFolder,
        },
        settings::{Change, SetupPart},
    },
    habitat::HabitatKind,
};
use meh_proto::folder::{Found, Look};
use mehd::habitat::LivesIn;
use std::{collections::BTreeMap, fs, path::PathBuf};

fn new(device: DeviceId, name: &str) -> StartProject {
    StartProject {
        project: ProjectId::made_at(1),
        device,
        name: name.to_owned(),
        path: None,
        commit: None,
    }
}

impl Remote {
    fn user(&self) -> PathBuf {
        self.net.dir.join("user").canonicalize().unwrap()
    }

    async fn make(&self, new: &StartProject) -> ProjectId {
        self.app.ask(new.clone()).await.unwrap().project
    }

    async fn why_not(&self, new: &StartProject) -> String {
        refusal(self.app.ask(new.clone()).await)
    }

    async fn add_folder(&self, path: &str) -> Result<ProjectId, ClientError> {
        let (device, path) = (self.worker, path.to_owned());
        let added = self.app.ask(AddProject {
            project: ProjectId::made_at(1),
            from: AddProjectFrom::Folder { device, path },
        });
        Ok(added.await?.project)
    }

    async fn looks(&self, path: &str) -> Result<Unstarted, ClientError> {
        let (device, path) = (self.worker, path.to_owned());
        self.app.ask(GetUnstarted { device, path }).await
    }

    async fn look(&self, path: &str) -> Unstarted {
        self.looks(path).await.unwrap()
    }

    fn checkout(&self, project: ProjectId) -> PathBuf {
        let its = self
            .local_device
            .worker()
            .setting::<BTreeMap<ProjectId, PathBuf>>("checkouts");
        its.unwrap()[&project].clone()
    }
}

fn committed(repo: &std::path::Path) -> String {
    git(repo, "ls-tree -r --name-only HEAD").replace('\n', " ")
}

fn is_no_repository(refused: Result<ProjectId, ClientError>) {
    let Err(ClientError::Refused { code, message }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, ErrorCode::NotARepository, "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_and_a_device_are_enough_to_start_a_first_thread() {
    let mut r = remote().await;
    drop(r.ready().await);
    let clones = r.net.dir.join("gpu-01/repositories");
    let asked = new(r.worker, " My App ");
    let id = r.make(&asked).await;
    let again = r.make(&asked).await;
    assert_eq!(again, id, "the answer was lost");
    let project = &r.net.gateway.index().state.projects[&id];
    assert_eq!((&*project.name, &project.remote), ("My App", &None));
    assert_eq!(fs::read_dir(&clones).unwrap().count(), 1);
    let repo = r.checkout(id);
    assert_eq!(repo, clones.join("my-app").canonicalize().unwrap());
    assert_eq!(committed(&repo), "");
    uses(&r, id).await;

    r.project = id;
    let thread = r.start("one").await;
    let tree = r.local_device.worker().habitat(thread).unwrap().runs_in();
    let base = r.local_device.worker().local(thread).unwrap().worktree.base;
    assert!(tree.join(".git").exists());
    assert_eq!(base, git(&repo, "rev-parse HEAD"));

    let second = r.make(&new(r.worker, "My App")).await;
    assert!(r.checkout(second).ends_with("my-app-2"));
    let offers = GetProjectOffers {
        device: Some(r.worker),
        look: Some(LookIn::Device),
    };
    let offers = r.app.ask(offers).await.unwrap().offers;
    assert!(
        offers.iter().all(|it| !it.name.starts_with("my-app")),
        "it isn't one to add"
    );
    for name in ["", "a/b"] {
        assert!(r.why_not(&new(r.worker, name)).await.contains("name"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_without_a_repository_becomes_one_only_when_asked() {
    let r = remote().await;
    drop(r.ready().await);
    let user = r.user();
    fs::create_dir(user.join("empty")).unwrap();
    for name in ["files", "kept", "begun"] {
        fs::create_dir(user.join(name)).unwrap();
        fs::write(user.join(name).join("a.txt"), "a").unwrap();
        fs::write(user.join(name).join(".env"), "KEY=1").unwrap();
    }
    git(&user.join("begun"), "init -q");
    let threads = r.net.gateway.index().state.projects.len();
    for (name, is_there, commits, files) in [
        ("src/typo", false, false, ""),
        ("empty", true, false, ""),
        ("files", true, true, ".env a.txt"),
        ("kept", true, false, ""),
        ("begun", true, true, ".env a.txt"),
    ] {
        let path = format!("~/{name}");
        is_no_repository(r.add_folder(&path).await);
        let seen = r.look(&path).await;
        assert_eq!((seen.is_there, &*seen.shown), (is_there, &*path));
        let folder = user.join(name);
        assert_eq!(folder.exists(), is_there, "looking makes nothing");
        assert_eq!(folder.join(".git").exists(), name == "begun");
        let has_files = seen.files.as_ref().map(|files| {
            let worth = files.worth_a_look.iter().map(|it| it.path.clone());
            (files.count, worth.collect::<Vec<_>>())
        });
        let expected = (folder.join("a.txt"))
            .exists()
            .then(|| (2, vec![".env".to_owned()]));
        assert_eq!(has_files, expected, "{name}");

        let mark = seen.files.and_then(|files| files.mark);
        let made = StartProject {
            path: Some(path.clone()),
            commit: mark.filter(|_| commits),
            ..new(r.worker, &seen.name)
        };
        let id = r.make(&made).await;
        assert_eq!(r.checkout(id), folder);
        assert_eq!(committed(&folder), files, "{name}");
        if name == "kept" {
            assert!(folder.join("a.txt").exists(), "it's left as it was");
        }
        let again = r.add_folder(&path).await.unwrap();
        assert_eq!(again, id, "it's a repository now, and a project");
    }
    assert_eq!(r.net.gateway.index().state.projects.len(), threads + 5);

    fs::create_dir(user.join("bare")).unwrap();
    git(&user.join("bare"), "init -q");
    let id = r.add_folder("~/bare").await.unwrap();
    assert_eq!(r.checkout(id), user.join("bare"));
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_only_committed_as_they_were_shown() {
    let r = remote().await;
    drop(r.ready().await);
    let folder = r.user().join("notes");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), "a").unwrap();
    let mark = r.look("~/notes").await.files.unwrap().mark;
    assert!(mark.is_some());
    fs::write(folder.join(".env"), "KEY=1").unwrap();
    let made = StartProject {
        path: Some("~/notes".to_owned()),
        commit: mark,
        ..new(r.worker, "notes")
    };
    let why = r.why_not(&made).await;
    assert_eq!(why, "the files in ~/notes just changed");
    assert!(!folder.join(".git").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn some_places_cant_be_a_project() {
    let r = remote().await;
    drop(r.ready().await);
    let user = r.user();
    for repository in ["src/api", "src/web"] {
        fs::create_dir_all(user.join(repository)).unwrap();
        git(&user.join(repository), "init -q");
        git(&user.join(repository), "commit -q --allow-empty -m one");
    }
    fs::write(user.join("file"), "").unwrap();
    let own = r.net.dir.join("gpu-01/worktrees/new").display().to_string();
    for (path, why) in [
        ("~", "too much for one project"),
        ("/", "too much for one project"),
        ("~/src/api", "is a repository already"),
        ("~/src/api/new", "is inside another repository, ~/src/api"),
        ("~/file", "isn't a folder"),
        ("~/file/new", "isn't a folder"),
        ("new", "type a whole path"),
        (&own, "where meh keeps its own files"),
    ] {
        let said = refusal(r.looks(path).await);
        assert!(said.contains(why), "{path}: {said}");
        let made = StartProject {
            path: Some(path.to_owned()),
            ..new(r.worker, "new")
        };
        let said = r.why_not(&made).await;
        assert!(said.contains(why), "{path}: {said}");
    }
    let id = r.add_folder("~/src/api").await.unwrap();
    fs::remove_dir_all(user.join("src/api")).unwrap();
    let made = StartProject {
        path: Some("~/src/api".to_owned()),
        ..new(r.worker, "other")
    };
    let said = r.why_not(&made).await;
    assert!(said.contains("api is already at ~/src/api"), "{said}");
    assert!(r.net.gateway.index().state.projects.contains_key(&id));
}

fn says_the_remote(project: ProjectId) -> Report {
    let remote = "https://github.com/acme/secret".to_owned();
    let info = WorkerInfo {
        projects: ProjectsThere {
            remotes: BTreeMap::from([(project, remote)]),
            ..ProjectsThere::default()
        },
        ..WorkerInfo::default()
    };
    Report::Info { info }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_device_its_made_on_can_say_a_new_projects_remote() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut its = ByHand::new(&net).await;
    let other = ByHand::new(&net).await;
    let id = its.worker;
    let group = Some("Work".to_owned());
    change(
        &app,
        [Asks::Set(Change::Group {
            of: Grouped::Device(id),
            group,
        })],
    )
    .await;
    let project = new(its.worker, "api");
    let adding = {
        let (app, project) = (app.clone(), project.clone());
        tokio::spawn(async move { app.ask(project).await })
    };
    let order = its.asked().await;
    let GatewayRequest::MakeProject(make) = &order.what else {
        panic!("{order:?}");
    };
    assert_eq!(make.project, project.project);
    assert!(net.projects().is_empty(), "not before it's made");
    its.answers(&order, Ok(json!("/srv/api")));
    let id = soon(adding).await.unwrap().unwrap().project;
    assert_eq!(net.projects()[&id].group.as_deref(), Some("Work"));

    let says = |by: &ByHand| {
        let report = vec![says_the_remote(id)];
        by.gateway.report(by.worker, by.link, report).unwrap();
        net.projects()[&id].remote.clone()
    };
    change(
        &app,
        [Asks::Set(Change::Group {
            of: Grouped::Project(id),
            group: None,
        })],
    )
    .await;
    assert_eq!(says(&other), None);
    change(
        &app,
        [Asks::Set(Change::Group {
            of: Grouped::Device(its.worker),
            group: None,
        })],
    )
    .await;
    assert!(says(&its).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_starts_one_as_the_desktop_app_does() {
    let mut r = remote().await;
    drop(r.ready().await);
    r.app = super::access::phone(&r.net, &r.app).await;
    let named = r.make(&new(r.worker, "Pocket")).await;
    let clones = r.net.dir.join("gpu-01/repositories");
    assert_eq!(r.checkout(named), clones.join("Pocket"));

    let folder = r.user().join("files");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), "a").unwrap();
    let seen = r.look("~/files").await;
    let made = StartProject {
        project: ProjectId::made_at(2),
        path: Some("~/files".into()),
        commit: seen.files.and_then(|files| files.mark),
        ..new(r.worker, &seen.name)
    };
    let id = r.make(&made).await;
    assert_eq!(r.checkout(id), folder);
    assert_eq!(committed(&folder), "a.txt");

    r.project = named;
    let thread = r.start("one").await;
    assert!(r.local_device.worker().local(thread).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_of_repositories_becomes_a_plain_folder_project() {
    let mut r = remote().await;
    drop(r.ready().await);
    let user = r.user();
    let code = user.join("code");
    for repository in [".github", "api", "web"] {
        let dir = code.join(repository);
        fs::create_dir_all(&dir).unwrap();
        git(&dir, "init -q");
        fs::write(dir.join("file.txt"), repository).unwrap();
    }
    fs::write(code.join("README.md"), "workspace").unwrap();

    is_no_repository(r.add_folder("~/code").await);
    let seen = r.look("~/code").await;
    assert!(seen.is_there);
    assert!(seen.has_repositories);
    assert_eq!(seen.files, None);
    assert_eq!((&*seen.name, &*seen.shown), ("code", "~/code"));
    assert!(!code.join(".git").exists());

    let stale = StartProject {
        path: Some("~/code".into()),
        commit: Some("stale".into()),
        ..new(r.worker, "code")
    };
    assert_eq!(r.why_not(&stale).await, "the files in ~/code just changed");
    assert!(!code.join(".git").exists());

    let made = StartProject {
        path: Some("~/code".into()),
        commit: None,
        ..new(r.worker, "code")
    };
    let id = r.make(&made).await;
    assert_eq!(r.make(&made).await, id, "retried start stays idempotent");
    let project = &r.net.gateway.index().state.projects[&id];
    assert!(project.is_folder);
    assert_eq!(project.remote, None);
    assert_eq!(r.checkout(id), code);
    assert!(!code.join(".git").exists());
    assert_eq!(r.add_folder("~/code").await.unwrap(), id);
    uses(&r, id).await;

    let changes = [
        Change::SetUpWorktrees {
            project: id,
            part: SetupPart::Script(Some("true".into())),
        },
        Change::ProjectHabitat {
            project: id,
            habitat: Some(HabitatKind::Sandbox),
        },
    ];
    for change in changes {
        let refused = r
            .app
            .ask(meh_link::api::settings::ChangeSettings {
                changes: vec![change],
            })
            .await;
        assert!(refused.is_err());
    }
    let moved = r
        .app
        .ask(UseProjectFolder {
            project: id,
            device: r.worker,
            path: Some("~/elsewhere".into()),
            move_repo: true,
        })
        .await;
    assert!(moved.is_err());

    r.project = id;
    let thread = r.start("work across repos").await;
    let local = r.local_device.worker().local(thread).unwrap();
    assert_eq!(local.lives_in, LivesIn::Folder);
    assert!(local.worktree.branch.is_empty());
    let habitat = r.local_device.worker().habitat(thread).unwrap();
    assert_eq!(habitat.runs_in(), code);
    assert!(!code.join(".git").exists());

    let read = r
        .local_device
        .look_in_folder(
            thread,
            Look::Read {
                path: "api/file.txt".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(read.found, Found::Answer(json!({"text": "api"})));
    let changes = r
        .local_device
        .look_in_folder(thread, Look::Changes)
        .await
        .unwrap();
    assert_eq!(changes.found, Found::Answer(json!([])));

    r.local_device
        .worker()
        .archive(thread, meh_proto::event::Archived::ByHand)
        .await
        .unwrap();
    let cleaned = r
        .local_device
        .worker()
        .clean(
            thread,
            Some("false".into()),
            mehd::worker::OnUnsaved::SaveSome,
        )
        .await
        .unwrap();
    assert_eq!(cleaned, mehd::worker::Cleanup::Kept);
    assert!(!r.local_device.worker().local(thread).unwrap().removed);
    assert!(code.join("api/file.txt").exists());

    let mut backoff = mehd::local_device::RetryBackoff::default();
    r.local_device
        .clean_worktrees(&mut backoff, u64::MAX)
        .await
        .unwrap();
    assert!(!r.local_device.worker().local(thread).unwrap().removed);
    assert!(code.join("api/file.txt").exists());

    r.local_device.worker().delete(thread).await.unwrap();
    assert!(code.join("api/file.txt").exists());
    assert!(code.join(".github/file.txt").exists());
    assert!(code.join("README.md").exists());
}
