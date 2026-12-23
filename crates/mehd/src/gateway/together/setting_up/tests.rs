use super::*;
use crate::gateway::bench::{Bench, Laptop, Worker};
use meh_link::{
    api::{
        Report, Scope, StartThread, What, WorkerCommand, WorkerInfo,
        extensions::{Check, ExtensionThere},
    },
    shared::{Profile, Project},
};
use meh_proto::{
    content::Block,
    extension::{Fix, Kept, Package, Works},
    id::{ProfileId, ProjectId},
    profile::{Account, Harness},
};
use meh_testing::soon;
use serde_json::json;
use tokio::task::JoinHandle;

const TOY: &str = "own:toy";

struct Home {
    _bench: Bench,
    gateway: Gateway,
    workers: [Worker; 2],
    laptop: Laptop,
}

fn lacks(what: &str) -> ExtensionThere {
    let works = Works::Missing {
        what: what.to_owned(),
        fix: Fix {
            setup: Some(format!("{what}, from https://example.com.")),
            ..Fix::default()
        },
    };
    there(works)
}

fn there(works: Works) -> ExtensionThere {
    ExtensionThere {
        installation: None,
        works,
        check: Check::Over,
    }
}

fn asked(start: &StartThread) -> &str {
    match &start.content[..] {
        [Block::Text { text, .. }] => text,
        other => panic!("{other:?}"),
    }
}

fn is_checked(what: &What) -> bool {
    matches!(what, What::Worker(it) if matches!(it.command, WorkerCommand::CheckExtension(_)))
}

fn is_started(what: &What) -> bool {
    matches!(what, What::Start(_) | What::StartInSandbox(_))
}

impl Home {
    fn new(has_a_profile: bool) -> Self {
        let bench = Bench::new();
        let gateway = bench.gateway.clone();
        let workers = [2, 3].map(|at| Worker::joins(&gateway, at));
        let laptop = Laptop::joins(&gateway);
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let added = bench.edits(|state| {
            let chats = Project {
                is_for_chats: true,
                ..Project::default()
            };
            state.projects = [(project, chats)].into();
            let its = Profile {
                name: "Codex".into(),
                harness: Harness::Codex,
                account: Account::key("sk-good-4f2a"),
                group: None,
            };
            if has_a_profile {
                state.profiles.insert(profile, its);
            }
            let ours = json!({"api": 11, "name": "Toy", "server": {"check": true}});
            let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
            let mut package = Package::new(manifest.to_string(), "");
            let server = json!({"mcpServers": {"toy": {"command": "node"}}});
            let files = &mut package.files;
            files.insert("mcp.json".to_owned(), server.to_string().into());
            state.extensions = [(TOY.to_owned(), Kept::without_files(&package))].into();
        });
        added.unwrap();
        for worker in &workers {
            let mut info = WorkerInfo {
                online: true,
                ..WorkerInfo::default()
            };
            info.extensions.checked = Some([(TOY.to_owned(), lacks("a wheel"))].into());
            info.agents.profiles = has_a_profile.then_some(profile).into_iter().collect();
            info.agents.installed = vec![Harness::Codex.name().into()];
            info.projects.has = [project].into();
            let hello = Report::Hello {
                info,
                threads: Default::default(),
                projects: Default::default(),
                profiles: Default::default(),
                there: Default::default(),
                parts: 0,
            };
            worker.reports(&gateway, hello);
        }
        Self {
            _bench: bench,
            gateway,
            workers,
            laptop,
        }
    }

    fn sets_up(&self, thread: ThreadId) -> JoinHandle<Result<SetupBegun>> {
        let caller = self.gateway.lets_in(self.laptop.id, &[Scope::Admin]);
        let extension = TOY.parse().unwrap();
        let asked = SetUpExtension { extension, thread };
        tokio::spawn(set_up_extension(
            self.gateway.clone(),
            caller.unwrap(),
            asked,
        ))
    }

    async fn checks_say(&mut self, says: [ExtensionThere; 2]) {
        for (worker, says) in self.workers.iter_mut().zip(says) {
            let order = worker.is_asked(is_checked).await;
            worker.answers(&self.gateway, order, &says);
        }
    }

    async fn starts(&mut self, at: usize) -> StartThread {
        let order = soon(async {
            loop {
                let order = self.workers[at].next_order().await;
                if is_started(&order.what) {
                    return order;
                }
            }
        });
        let order = order.await;
        let (What::Start(order::Start { start, .. })
        | What::StartInSandbox(order::StartInSandbox {
            start: order::Start { start, .. },
        })) = order.what
        else {
            unreachable!("it starts a thread");
        };
        self.workers[at].answers(&self.gateway, order.id, &start.id);
        *start
    }
}

#[tokio::test]
async fn one_thread_hears_what_each_device_lacks_now() {
    let mut home = Home::new(true);
    let thread = ThreadId::made_at(1);
    let begun = home.sets_up(thread);
    home.checks_say([lacks("a wheel"), lacks("an axle")]).await;
    let start = home.starts(0).await;
    let begun = soon(begun).await.unwrap().unwrap();
    assert_eq!(begun, SetupBegun::Started { thread });
    assert!(home.workers[1].wasnt_asked(is_started));
    assert_eq!(
        (start.id, start.title.as_deref()),
        (thread, Some("Set up Toy"))
    );
    let asks = asked(&start);
    assert!(asks.starts_with("Set up Toy on gpu-2 and gpu-3."), "{asks}");
    assert!(asks.contains("On gpu-2: it needs a wheel.\na wheel, from https://example.com."));
    assert!(asks.contains("On gpu-3: it needs an axle."), "{asks}");
    assert!(asks.contains("Start a subthread on each"), "{asks}");
}

#[tokio::test]
async fn what_several_lack_is_said_once() {
    let mut home = Home::new(true);
    let begun = home.sets_up(ThreadId::made_at(1));
    home.checks_say([lacks("a wheel"), lacks("a wheel")]).await;
    let start = home.starts(0).await;
    soon(begun).await.unwrap().unwrap();
    let asks = asked(&start);
    assert!(asks.contains("On gpu-2 and gpu-3: it needs a wheel."));
    assert_eq!(asks.matches("https://example.com").count(), 1, "{asks}");
}

#[tokio::test]
async fn a_lone_device_is_set_up_in_the_thread_itself() {
    let mut home = Home::new(true);
    let begun = home.sets_up(ThreadId::made_at(1));
    let ready = there(Works::READY);
    home.checks_say([ready, lacks("an axle")]).await;
    let start = home.starts(1).await;
    soon(begun).await.unwrap().unwrap();
    let asks = asked(&start);
    assert!(asks.starts_with("Set up Toy on gpu-3."), "{asks}");
    assert!(
        !asks.contains("gpu-2") && !asks.contains("subthread"),
        "{asks}"
    );
}

#[tokio::test]
async fn nothing_starts_if_all_have_it_by_now() {
    let mut home = Home::new(true);
    let begun = home.sets_up(ThreadId::made_at(1));
    let ready = || there(Works::READY);
    home.checks_say([ready(), ready()]).await;
    assert_eq!(soon(begun).await.unwrap().unwrap(), SetupBegun::Ready);
    assert!(home.workers.iter_mut().all(|it| it.wasnt_asked(is_started)));
}

#[tokio::test]
async fn without_a_profile_it_says_where_one_is_missing() {
    let mut home = Home::new(false);
    let begun = home.sets_up(ThreadId::made_at(1));
    home.checks_say([lacks("a wheel"), lacks("a wheel")]).await;
    let device = home.workers[0].id;
    let begun = soon(begun).await.unwrap().unwrap();
    assert_eq!(begun, SetupBegun::NoProfile { device });
}
