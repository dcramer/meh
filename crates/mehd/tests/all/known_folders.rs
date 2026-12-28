use crate::{
    an_agent_worked_in,
    asks::{Asks, change},
    place::Place,
};
use meh_link::{
    api::{
        CloneFolder,
        devices::{GetCloneFolders, GetIndex, UseCloneFolder},
        projects::{AddProject, AddProjectFrom, GetProjectOffers, LookIn},
    },
    client::Client,
};
use meh_proto::id::{DeviceId, ProjectId};
use meh_testing::TestDir;
use std::{
    fs::{File, FileTimes},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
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
        let git = mehd::git::command().args(line).current_dir(folder).status();
        assert!(git.unwrap().success());
    }
}

struct Mac {
    _place: Place,
    home: PathBuf,
    client: Client,
    worker: DeviceId,
}

impl Mac {
    async fn whose_reads_show() -> Self {
        Self::within(TestDir::where_reads_show()).await
    }

    async fn within(folder: TestDir) -> Self {
        let place = Place::within(folder);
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
            _place: place,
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
        let ops = [Asks::Cloned {
            id,
            name: name.into(),
            remote: remote(name),
        }];
        change(&self.client, ops).await;
        id
    }

    async fn has(&self) -> Vec<ProjectId> {
        let index: meh_link::api::Index = self.client.ask(GetIndex::OURS).await.unwrap();
        index.workers[&self.worker]
            .projects
            .has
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
    let mac = Mac::whose_reads_show().await;
    let watch = mac.watch();
    mac.add("web", 1).await;
    mac.add("docs", 2).await;
    mac.add("tool", 3).await;
    let api = mac.add("api", 4).await;
    mac.until_it_has(api).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
    assert_eq!(mac.has().await, [api]);
}

#[tokio::test(flavor = "multi_thread")]
async fn whats_offered_opens_no_guarded_folder() {
    let mac = Mac::whose_reads_show().await;
    let watch = mac.watch();
    let asked = GetProjectOffers {
        device: Some(mac.worker),
        look: Some(LookIn::Device),
    };
    let offers = async || mac.client.ask(asked).await.unwrap().offers;
    let offers = meh_testing::until(offers, |offers| !offers.is_empty()).await;
    let at = |shown: &str| offers.iter().find(|it| it.shown.as_deref() == Some(shown));
    assert_eq!(at("~/code/api").unwrap().remote, Some(remote("api")));
    assert_eq!(at("~/code/tool"), None, "no agent worked there");
    let papers = at("~/Documents/web").expect("shown from its path alone");
    assert_eq!((papers.name.as_str(), &papers.remote), ("web", &None));
    for never_one in ["~/Documents", "~/Documents/web/.claude/worktrees/one"] {
        assert_eq!(at(never_one), None);
    }
    let folders = GetCloneFolders { device: mac.worker };
    let folders = mac.client.ask(folders).await.unwrap().found;
    let code = CloneFolder {
        path: "~/code".into(),
        repositories: 1,
    };
    assert_eq!(folders, [code]);
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repositorys_settings_open_no_guarded_folder_and_yours_still_count() {
    let mac = Mac::whose_reads_show().await;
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
    let mac = Mac::whose_reads_show().await;
    let src = mac.home.join("src");
    repository(&src.join("site"), "site");
    repository(&src.join(".late.cloning"), "late");
    symlink(mac.home.join("Documents/docs"), src.join("docs")).unwrap();
    std::fs::create_dir(src.join("web")).unwrap();
    let elsewhere = mac.home.join("Documents/web/.git");
    let elsewhere = format!("gitdir: {}", elsewhere.display());
    std::fs::write(src.join("web/.git"), elsewhere).unwrap();
    let clones_to = UseCloneFolder {
        device: mac.worker,
        folder: Some("~/src".into()),
        move_repos: false,
    };
    mac.client.ask(clones_to).await.unwrap();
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
    let mac = Mac::within(TestDir::new()).await;
    let web = mac.add("web", 1).await;
    let added = mac.client.ask(AddProject {
        project: ProjectId::made_at(2),
        from: AddProjectFrom::Folder {
            device: mac.worker,
            path: "~/Documents/web".into(),
        },
    });
    assert_eq!(added.await.unwrap().project, web);
    mac.until_it_has(web).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_is_found_from_its_worktree_or_a_folder_thats_gone() {
    let mac = Mac::whose_reads_show().await;
    let work = mac.home.join("work");
    let worktree_of = |repository: &Path, at: &Path| {
        for line in [
            "-c user.name=dana -c user.email=dana@acme.dev commit -q --allow-empty -m one",
            &format!("worktree add -q --detach {}", at.display()),
        ] {
            let mut git = mehd::git::command();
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
    let found = async || {
        let asked = GetProjectOffers {
            device: Some(mac.worker),
            look: Some(LookIn::Device),
        };
        let offers = mac.client.ask(asked).await.unwrap().offers;
        let shown = offers.into_iter().filter_map(|it| it.shown);
        shown.collect::<Vec<_>>()
    };
    let found = meh_testing::until(found, |found| found.len() == 2).await;
    for own in ["~/work/notes", "~/work/site"] {
        assert!(found.iter().any(|it| it == own), "by its own folder");
    }
    mac.add("docs", 1).await;
    let site = mac.add("site", 2).await;
    let notes = mac.add("notes", 3).await;
    mac.until_it_has(site).await;
    mac.until_it_has(notes).await;
    assert_eq!(watch.opened(), Vec::<PathBuf>::new());
    assert_eq!(mac.has().await, [site, notes]);
}
