use super::{
    adding::{ByHand, uses},
    *,
};
use meh_link::api::{FoundRepository, ProjectsThere, Report, Unstarted, What, WorkerInfo};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Clone, serde::Serialize)]
struct NewProject {
    worker: DeviceId,
    name: String,
    path: Option<String>,
    commit: Option<String>,
}

fn new(worker: DeviceId, name: &str) -> NewProject {
    NewProject {
        worker,
        name: name.to_owned(),
        path: None,
        commit: None,
    }
}

fn asked(from: &impl serde::Serialize) -> Value {
    json!({"id": ProjectId::made_at(1), "from": from})
}

impl Remote {
    fn user(&self) -> PathBuf {
        self.net.dir.join("user").canonicalize().unwrap()
    }

    async fn make(&self, new: &NewProject) -> ProjectId {
        self.app.post("/v1/projects", &asked(new)).await.unwrap()
    }

    async fn why_not(&self, new: &NewProject) -> String {
        refusal(self.app.post("/v1/projects", &asked(new)).await)
    }

    async fn add_folder(&self, path: &str) -> Result<ProjectId, ClientError> {
        let folder = json!({"worker": self.worker, "path": path});
        self.app.post("/v1/projects", &asked(&folder)).await
    }

    async fn on_worker<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        what: Value,
    ) -> Result<T, ClientError> {
        let path = format!("/v1/workers/{}", self.worker);
        self.app.post(&path, &what).await
    }

    async fn look(&self, path: &str) -> Unstarted {
        let look = json!({"do": "look_for_new", "path": path});
        self.on_worker(look).await.unwrap()
    }

    fn checkout(&self, project: ProjectId) -> PathBuf {
        let its = self
            .desk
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
    let asked = asked(&new(r.worker, " My App "));
    let id: ProjectId = r.app.post("/v1/projects", &asked).await.unwrap();
    let again: ProjectId = r.app.post("/v1/projects", &asked).await.unwrap();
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
    let tree = r.desk.worker().local(thread).unwrap().worktree;
    assert!(tree.path.join(".git").exists());
    assert_eq!(tree.base, git(&repo, "rev-parse HEAD"));

    let second = r.make(&new(r.worker, "My App")).await;
    assert!(r.checkout(second).ends_with("my-app-2"));
    let known = json!({"do": "known_repositories"});
    let known: Vec<FoundRepository> = r.on_worker(known).await.unwrap();
    let its = known.iter().find(|it| it.name == "my-app").unwrap();
    assert_eq!(its.used_for, Some(id), "it isn't one to add");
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
        let made = NewProject {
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
    let made = NewProject {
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
        ("~/src", "it has repositories in it"),
        ("~/src/api", "is a repository already"),
        ("~/src/api/new", "is inside another repository, ~/src/api"),
        ("~/file", "isn't a folder"),
        ("~/file/new", "isn't a folder"),
        ("new", "type a whole path"),
        (&own, "where meh keeps its own files"),
    ] {
        let look = json!({"do": "look_for_new", "path": path});
        let said = refusal(r.on_worker(look).await);
        assert!(said.contains(why), "{path}: {said}");
        let made = NewProject {
            path: Some(path.to_owned()),
            ..new(r.worker, "new")
        };
        let said = r.why_not(&made).await;
        assert!(said.contains(why), "{path}: {said}");
    }
    let id = r.add_folder("~/src/api").await.unwrap();
    fs::remove_dir_all(user.join("src/api")).unwrap();
    let made = NewProject {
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
    change(&app, [Op::DeviceGroup { id, group }]).await;
    let project = asked(&new(its.worker, "api"));
    let adding = {
        let (app, project) = (app.clone(), project.clone());
        tokio::spawn(async move { app.post::<ProjectId>("/v1/projects", &project).await })
    };
    let order = its.asked().await;
    let What::MakeProject(make) = &order.what else {
        panic!("{order:?}");
    };
    assert_eq!(json!(make.project), project["id"]);
    assert!(net.projects().is_empty(), "not before it's made");
    its.answers(&order, Ok(json!("/srv/api")));
    let id = soon(adding).await.unwrap().unwrap();
    assert_eq!(net.projects()[&id].group.as_deref(), Some("Work"));

    let says = |by: &ByHand| {
        let report = vec![says_the_remote(id)];
        by.gateway.report(by.worker, by.link, report).unwrap();
        net.projects()[&id].remote.clone()
    };
    change(&app, [Op::ProjectGroup { id, group: None }]).await;
    assert_eq!(says(&other), None);
    change(
        &app,
        [Op::DeviceGroup {
            id: its.worker,
            group: None,
        }],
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
    let made = NewProject {
        path: Some("~/files".into()),
        commit: seen.files.and_then(|files| files.mark),
        ..new(r.worker, &seen.name)
    };
    let asked = json!({"id": ProjectId::made_at(2), "from": made});
    let id: ProjectId = r.app.post("/v1/projects", &asked).await.unwrap();
    assert_eq!(r.checkout(id), folder);
    assert_eq!(committed(&folder), "a.txt");

    r.project = named;
    let thread = r.start("one").await;
    assert!(r.desk.worker().local(thread).is_ok());
}
