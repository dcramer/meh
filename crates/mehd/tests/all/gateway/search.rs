use super::*;
use meh_link::search::{Results, Search, Searched};

struct Two {
    remote: Remote,
    own: Desk,
    news: Stream<News>,
    index: Index,
}

async fn two() -> Two {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let own = remote.net.own_desk();
    let id = own.own();
    let online = |index: &Index| index.workers.get(&id).is_some_and(|w| w.online);
    until(&mut news, &mut index, online).await;
    let path = remote.net.dir.join("repo").display().to_string();
    for command in [
        json!({"do": "find_accounts"}),
        json!({"do": "checkout", "project": remote.project, "path": path}),
    ] {
        let to = format!("/v1/workers/{id}");
        remote.app.post::<Value>(&to, &command).await.unwrap();
    }
    let is_ready = |index: &Index| {
        let info = &index.workers[&id];
        info.projects.has.contains(&remote.project)
            && info.agents.profiles.contains(&remote.profile)
    };
    until(&mut news, &mut index, is_ready).await;
    Two {
        remote,
        own,
        news,
        index,
    }
}

impl Two {
    async fn start(&mut self, on: DeviceId, text: &str) -> ThreadId {
        let start = StartThread {
            id: ThreadId::made_at(1),
            on: Where::Computer { id: on },
            project: self.remote.project,
            profile: self.remote.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent: None,
            sender: None,
            title: Some(format!("On {text}")),
            notes: Default::default(),
            message: None,
        };
        let id = start.id;
        let app = &self.remote.app;
        app.post::<ThreadId>("/v1/threads", &start).await.unwrap();
        let its = [&self.own, &self.remote.desk].map(Desk::worker);
        let its = its.into_iter().find(|its| its.summary(id).is_ok());
        settled(its.unwrap()).await;
        let is_listed = |index: &Index| index.threads.contains_key(&id);
        until(&mut self.news, &mut self.index, is_listed).await;
        id
    }

    async fn search(&self, words: &str) -> Searched {
        let search = Search {
            words: words.into(),
            project: None,
            file: None,
        };
        let path = search.path();
        let mut answers = self.remote.app.stream::<Results>(&path).await.unwrap();
        let mut searched = Searched::default();
        soon(async {
            while !searched.is_done {
                searched.take(answers.next().await.unwrap());
            }
        })
        .await;
        searched
    }
}

fn threads(searched: &Searched) -> Vec<ThreadId> {
    searched.hits.iter().map(|hit| hit.thread).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_device_is_searched_and_one_thats_off_is_named() {
    let mut two = two().await;
    let there = two.start(two.remote.worker, "sqlx there").await;
    let here = two.start(two.own.own(), "sqlx here").await;

    let searched = two.search("sqlx").await;
    assert_eq!(threads(&searched), [here, there], "newest first");
    assert_eq!(searched.no_answer, []);
    assert_eq!(threads(&two.search("sqlx the").await), [there]);
    assert_eq!(two.search("cookie").await.hits, []);

    two.remote.link.abort();
    let worker = two.remote.worker;
    let is_off = |index: &Index| !index.workers[&worker].online;
    until(&mut two.news, &mut two.index, is_off).await;
    let searched = two.search("sqlx").await;
    assert_eq!(threads(&searched), [here]);
    assert_eq!(searched.no_answer, [worker]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_finds_what_was_tried_and_reads_around_it() {
    let mut two = two().await;
    let there = two.start(two.remote.worker, "sqlx there").await;
    let here = two.start(two.own.own(), "sqlx here").await;
    let tools = Tools::new();
    tools.connect(two.own.clone());
    let use_tool = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        async move { soon(tools.run(here, name, arguments)).await }
    };

    let found = use_tool("thread_search", json!({"words": "sqlx"})).await;
    let found = found.unwrap();
    assert!(found.contains(" \"On sqlx there\", "), "{found}");
    assert!(!found.contains("On sqlx here"), "not itself: {found}");
    let (name, rest) = found.split_once(' ').unwrap();
    let at = rest.split_once(", at ").unwrap().1.split_once(':').unwrap();
    let at: u64 = at.0.parse().unwrap();
    let read = json!({"thread": name, "at": at, "limit": 1});
    let read = use_tool("thread_read", read).await.unwrap();
    assert!(read.contains("sqlx there"), "{read}");

    let nothing = use_tool("thread_search", json!({"words": "cookie"})).await;
    assert_eq!(nothing.unwrap(), "Nothing found.");
    let nothing = use_tool("thread_search", json!({"file": "due.rs"})).await;
    assert_eq!(nothing.unwrap(), "Nothing found.");
    let refused = use_tool("thread_search", json!({"words": " - "})).await;
    assert_eq!(refused.unwrap_err().exit, Exit::Usage);

    two.remote.link.abort();
    let is_off = |index: &Index| !index.workers[&two.remote.worker].online;
    until(&mut two.news, &mut two.index, is_off).await;
    let found = use_tool("thread_search", json!({"words": "sqlx"})).await;
    let expected = "Nothing found.\nNot searched, as they're offline or didn't answer: gpu-01";
    assert_eq!(found.unwrap(), expected, "{there} is off");
}
