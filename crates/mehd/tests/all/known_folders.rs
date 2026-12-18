use crate::{an_agent_worked_in, cli::Place};
use meh_link::{client::Client, shared::Op};
use meh_proto::id::{DeviceId, ProjectId};
use serde_json::{Value, json};
use std::{
    fs::{File, FileTimes},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, UNIX_EPOCH},
};

const GUARDED: [&str; 8] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library/Containers",
    "Library/Mobile Documents/com~apple~CloudDocs",
    "Movies",
    "Music",
    "Pictures/Photos Library.photoslibrary",
];

struct Watch(Vec<PathBuf>);

impl Watch {
    fn over(folders: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut all: Vec<_> = folders.into_iter().collect();
        let mut next = 0;
        while let Some(at) = all.get(next).cloned() {
            next += 1;
            if at.is_dir() {
                let inside = std::fs::read_dir(at).unwrap().flatten();
                all.extend(inside.map(|entry| entry.path()));
            }
        }
        let watch = Self(all);
        watch.forget();
        assert!(watch.opened().is_empty());
        let first = watch.0.iter().find(|at| at.ends_with("config")).unwrap();
        std::fs::read(first).unwrap();
        assert_eq!(
            watch.opened(),
            std::slice::from_ref(first),
            "reads show here"
        );
        watch.forget();
        watch
    }

    fn forget(&self) {
        let long_ago = FileTimes::new().set_accessed(UNIX_EPOCH);
        for at in &self.0 {
            File::open(at).unwrap().set_times(long_ago).unwrap();
        }
    }

    fn opened(&self) -> Vec<PathBuf> {
        let was_read = |at: &&PathBuf| at.metadata().unwrap().accessed().unwrap() != UNIX_EPOCH;
        self.0.iter().filter(was_read).cloned().collect()
    }
}

fn remote(name: &str) -> String {
    format!("https://github.com/acme/{name}.git")
}

fn repository(folder: &Path, name: &str) {
    std::fs::create_dir_all(folder).unwrap();
    for line in [
        vec!["init", "-q"],
        vec!["remote", "add", "origin", &remote(name)],
    ] {
        let git = Command::new("git").args(line).current_dir(folder).status();
        assert!(git.unwrap().success());
    }
}

struct Mac {
    place: Place,
    home: PathBuf,
    client: Client,
    worker: DeviceId,
}

impl Mac {
    async fn new() -> Self {
        let place = Place::new();
        let home = place.folder.join("home");
        for folder in GUARDED {
            repository(&home.join(folder).join("web"), "web");
        }
        repository(&home.join("code/api"), "api");
        repository(&home.join("code/tool"), "tool");
        symlink(home.join("Documents"), home.join("papers")).unwrap();
        repository(&home.join("Documents/docs"), "docs");
        let worked_in = ["code/api", "papers/docs", "papers/web/src"].map(|at| home.join(at));
        let never_one = ["Documents", "Documents/web/.claude/worktrees/one"];
        let inside = [home.join("Documents/web/src")];
        let never_one = never_one.map(|at| home.join(at));
        let worked_in = worked_in.into_iter().chain(never_one).chain(inside);
        an_agent_worked_in(
            &home,
            worked_in.chain(GUARDED.map(|at| home.join(at).join("web"))),
        );
        let place = place.start_as_a_gateway().await;
        let (client, index) = place.client("furnisher").await;
        let worker = *index.workers.keys().next().unwrap();
        Self {
            place,
            home,
            client,
            worker,
        }
    }

    fn watch(&self) -> Watch {
        let guarded = GUARDED.map(|folder| self.home.join(folder));
        Watch::over(guarded.into_iter().chain([self.home.join("code/tool")]))
    }

    async fn add(&self, name: &str, at: u64) -> ProjectId {
        let id = ProjectId::made_at(at);
        let ops = [
            Op::Project {
                id,
                name: name.into(),
            },
            Op::ProjectRemote {
                id,
                remote: Some(remote(name)),
            },
        ];
        self.place.change(&self.client, ops).await;
        id
    }

    async fn ask(&self, command: Value) -> Value {
        let path = format!("/v1/workers/{}", self.worker);
        self.client.post::<Value>(&path, &command).await.unwrap()
    }

    async fn has(&self) -> Vec<ProjectId> {
        let index: meh_link::api::Index = self.client.get("/v1/index").await.unwrap();
        index.workers[&self.worker]
            .projects
            .iter()
            .copied()
            .collect()
    }

    async fn until_it_has(&self, project: ProjectId) {
        meh_testing::until(async || self.has().await, |has| has.contains(&project)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_project_is_only_looked_for_where_an_agent_worked() {
    let mac = Mac::new().await;
    let watch = mac.watch();
    mac.add("web", 1).await;
    mac.add("docs", 2).await;
    mac.add("tool", 3).await;
    let api = mac.add("api", 4).await;
    mac.until_it_has(api).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
    assert_eq!(mac.has().await, [api]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_apps_questions_dont_search_the_disk_either() {
    let mac = Mac::new().await;
    let watch = mac.watch();
    let found = mac.ask(json!({"do": "find_repositories"})).await;
    let folders = mac.ask(json!({"do": "find_clone_folders"})).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
    let found = found.as_array().unwrap();
    let at = |path: &str| {
        let path = mac.home.join(path).display().to_string();
        found.iter().find(|it| it["path"] == path)
    };
    assert_eq!(at("code/api").unwrap()["remote"], remote("api"));
    assert_eq!(at("code/tool"), None, "no agent worked there");
    let papers = at("Documents/web").expect("shown from its path alone");
    assert_eq!(
        (&papers["name"], &papers["remote"]),
        (&json!("web"), &Value::Null)
    );
    for never_one in ["Documents", "Documents/web/.claude/worktrees/one"] {
        assert_eq!(at(never_one), None);
    }
    assert_eq!(
        folders["found"],
        json!([{"path": "~/code", "repositories": 1}])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repositorys_settings_open_no_guarded_folder_and_yours_still_count() {
    let mac = Mac::new().await;
    let at = |path: &str| mac.home.join(path);
    std::fs::write(at("Documents/gitconfig"), "[user]\nname = Dana\n").unwrap();
    let shortcut = "[url \"https://github.com/\"]\ninsteadOf = gh:\n";
    std::fs::write(at(".gitconfig"), shortcut).unwrap();
    let origin = "[remote \"origin\"]\nurl = gh:acme/api.git\nurl = gh:acme/copy.git\n";
    let included = "[include]\npath = ~/Documents/gitconfig\n";
    let config = at("code/api/.git/config");
    std::fs::write(config, format!("{included}{origin}")).unwrap();
    let watch = mac.watch();
    let api = mac.add("api", 1).await;
    mac.until_it_has(api).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_project_is_found_in_the_folder_for_clones() {
    let mac = Mac::new().await;
    let src = mac.home.join("src");
    repository(&src.join("site"), "site");
    repository(&src.join(".late.cloning"), "late");
    symlink(mac.home.join("Documents/docs"), src.join("docs")).unwrap();
    std::fs::create_dir(src.join("web")).unwrap();
    let elsewhere = mac.home.join("Documents/web/.git");
    let elsewhere = format!("gitdir: {}", elsewhere.display());
    std::fs::write(src.join("web/.git"), elsewhere).unwrap();
    mac.ask(json!({"do": "clone_to", "folder": "~/src"})).await;
    let watch = mac.watch();
    for (at, name) in ["late", "docs", "web"].into_iter().enumerate() {
        mac.add(name, at as u64 + 1).await;
    }
    let site = mac.add("site", 5).await;
    mac.until_it_has(site).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
    assert_eq!(mac.has().await, [site]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guarded_folder_is_used_once_its_typed() {
    let mac = Mac::new().await;
    let web = mac.add("web", 1).await;
    let typed = json!({"worker": mac.worker, "path": "~/Documents/web"});
    let add = json!({"id": ProjectId::made_at(2), "from": typed});
    let added: ProjectId = mac.client.post("/v1/projects", &add).await.unwrap();
    assert_eq!(added, web);
    mac.until_it_has(web).await;
    let found = mac.ask(json!({"do": "known_repositories"})).await;
    for path in ["Documents/web", "Documents/web/src"] {
        let path = mac.home.join(path).display().to_string();
        let mut found = found.as_array().unwrap().iter();
        let its = found.find(|it| it["path"] == path).unwrap();
        assert_eq!(its["remote"], remote("web"), "its project's");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_is_found_from_its_worktree_or_a_folder_thats_gone() {
    let mac = Mac::new().await;
    let work = mac.home.join("work");
    let worktree_of = |repository: &Path, at: &Path| {
        for line in [
            "-c user.name=dana -c user.email=dana@acme.dev commit -q --allow-empty -m one",
            &format!("worktree add -q --detach {}", at.display()),
        ] {
            let mut git = Command::new("git");
            let git = git.args(line.split(' ')).current_dir(repository);
            assert!(git.status().unwrap().success());
        }
    };
    repository(&work.join("site"), "site");
    worktree_of(&work.join("site"), &work.join("site-two"));
    repository(&work.join("notes"), "notes");
    worktree_of(&mac.home.join("Documents/docs"), &work.join("docs-two"));
    let gone = work.join("notes/.claude/worktrees/one");
    let worked_in = [work.join("site-two/src"), work.join("docs-two"), gone];
    an_agent_worked_in(&mac.home, worked_in);
    let watch = mac.watch();
    mac.add("docs", 1).await;
    let site = mac.add("site", 2).await;
    let notes = mac.add("notes", 3).await;
    mac.until_it_has(site).await;
    mac.until_it_has(notes).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
    assert_eq!(mac.has().await, [site, notes]);
    let found = mac.ask(json!({"do": "known_repositories"})).await;
    let found = found.as_array().unwrap().iter();
    let found: std::collections::BTreeSet<_> = found.map(|it| it["shown"].as_str()).collect();
    assert_eq!(
        found,
        [Some("~/work/notes"), Some("~/work/site")].into(),
        "each once, by its own folder"
    );
}
