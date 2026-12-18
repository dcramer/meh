use super::*;
use meh_link::api::{Input, Sight};
use meh_proto::extension::{Package, SERVERS};

const TOY: &str = "own:toy";

fn package(server: &str) -> Package {
    let its = json!({"command": "node", "args": ["${PLUGIN_ROOT}/toy.mjs"]});
    let servers = json!({"mcpServers": {"toy": its}}).to_string();
    let manifest = json!({"name": "toy", "extensions": {"tools.meh": {}}});
    Package {
        files: [
            (SERVERS.to_owned(), servers.into()),
            ("toy.mjs".to_owned(), server.into()),
        ]
        .into(),
        ..Package::new(manifest.to_string(), "")
    }
}

fn kept(package: Option<Package>) -> Op {
    let id = TOY.to_owned();
    Op::ExtensionKept { id, package }
}

fn turned(on: bool) -> Op {
    let id = TOY.to_owned();
    Op::Extension { id, on }
}

impl Remote {
    async fn calls(&self, thread: ThreadId, tool: &str, about: Value) -> Result<String, String> {
        let asked = json!({"name": tool, "arguments": about});
        let proxy = self.desk.proxy();
        let answer = proxy
            .agent(&self.desk, thread, "toy", "tools/call", asked)
            .await;
        let answer = answer.map_err(|why| why.message)?;
        Ok(answer["content"][0]["text"].as_str().unwrap().to_owned())
    }

    async fn sees_a_page(&self, thread: ThreadId) -> Sight {
        let is_there = |sight: &Sight| sight.picture.is_some();
        meh_testing::until(async || self.sees(thread, 0).await, is_there).await
    }

    async fn sees(&self, thread: ThreadId, after: u64) -> Sight {
        let see = json!({"do": "see_screen", "by": TOY, "after": after});
        let path = format!("/v1/threads/{thread}");
        self.app.post(&path, &see).await.unwrap()
    }

    async fn serves(&self, thread: ThreadId, is_on: bool) {
        meh_testing::until(
            async || self.desk.mcp_servers(thread),
            |all| (*all == ["toy"]) == is_on,
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extension_brings_tools_and_a_screen_for_as_long_as_it_is_on() {
    let remote = remote().await;
    remote.ready().await;
    let code = include_str!("toy.mjs");
    change(&remote.app, [kept(Some(package(code)))]).await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    assert_eq!(remote.sees(thread, 0).await, Sight::default());

    let show = |jpeg: &str| json!({"jpeg": jpeg, "says": "localhost:3000"});
    let data = remote.calls(thread, "show", show("one")).await.unwrap();
    assert!(data.ends_with(&format!("{thread}/toy")), "{data}");
    assert!(std::path::Path::new(&data).is_dir());
    let first = remote.sees_a_page(thread).await;
    let picture = first.picture.unwrap();
    assert_eq!((&*picture.jpeg.0, picture.width), (&b"one"[..], 1280));
    let look = json!({"do": "look_in_folder", "look": {"look": "screen", "by": TOY}});
    let path = format!("/v1/threads/{thread}");
    let seen: Value = remote.app.post(&path, &look).await.unwrap();
    assert_eq!(seen["found"]["answer"]["says"], "localhost:3000");

    let heard = remote.calls(thread, "heard", json!({"what": "next"})).await;
    assert_eq!(heard.unwrap(), r#"[{"do":"watch"},{"do":"next"}]"#);
    let (next, shown) = tokio::join!(
        remote.sees(thread, first.at),
        remote.calls(thread, "show", show("two"))
    );
    shown.unwrap();
    assert_eq!(next.picture.unwrap().jpeg.0, b"two");

    let text = "hi".to_owned();
    let used = json!({"do": "use_screen", "by": TOY, "inputs": [Input::Text { text }]});
    let copied: Option<String> = remote.app.post(&path, &used).await.unwrap();
    assert_eq!(copied, None);
    let heard = remote.calls(thread, "heard", json!({"what": "text"})).await;
    let heard: Vec<Value> = serde_json::from_str(&heard.unwrap()).unwrap();
    assert!(heard.contains(&json!({"do": "text", "text": "hi"})));

    for (cut, words) in [(false, Some("words")), (true, None)] {
        let used = json!({"do": "use_screen", "by": TOY, "inputs": [Input::Copy { cut }]});
        let copied: Option<String> = remote.app.post(&path, &used).await.unwrap();
        assert_eq!(copied.as_deref(), words);
    }

    change(&remote.app, [turned(false)]).await;
    remote.serves(thread, false).await;
    let why = remote.calls(thread, "show", show("three")).await;
    assert!(why.unwrap_err().contains("no server called toy"));
    meh_testing::until(
        async || remote.sees(thread, 0).await,
        |sight| !sight.is_open,
    )
    .await;

    change(&remote.app, [turned(true)]).await;
    remote.serves(thread, true).await;
    remote.calls(thread, "show", show("four")).await.unwrap();
    remote.sees_a_page(thread).await;
}

fn is_running(process: &str) -> bool {
    let asked = std::process::Command::new("kill")
        .args(["-0", process])
        .stderr(std::process::Stdio::null())
        .status();
    asked.unwrap().success()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_only_runs_for_a_thread_that_uses_it() {
    let remote = remote().await;
    remote.ready().await;
    let code = include_str!("toy.mjs");
    change(&remote.app, [kept(Some(package(code)))]).await;
    let [asks, uses] = [remote.start("One").await, remote.start("Two").await];
    remote.serves(asks, true).await;
    let tools = async |thread| {
        let proxy = remote.desk.proxy();
        let listed = proxy.agent(&remote.desk, thread, "toy", "tools/list", json!({}));
        listed.await.unwrap()["tools"].as_array().unwrap().len()
    };
    assert_eq!(tools(asks).await, 4);
    let show = json!({"jpeg": "one", "says": "a"});
    let data = remote.calls(uses, "show", show).await.unwrap();
    assert_eq!(tools(uses).await, 4);
    let started = |thread: ThreadId| {
        let its = data.replace(&uses.to_string(), &thread.to_string());
        let all = std::fs::read_to_string(std::path::Path::new(&its).join("started"));
        let all = all.unwrap_or_default();
        all.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let asked = started(asks);
    assert_eq!((asked.len(), started(uses).len()), (1, 1));
    assert!(!is_running(&asked[0]) && is_running(&started(uses)[0]));

    let later = remote.start("Three").await;
    assert_eq!(tools(later).await, 4);
    assert!(started(later).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_takes_over_and_a_screen_that_ends_is_closed() {
    let remote = remote().await;
    remote.ready().await;
    let code = include_str!("toy.mjs");
    change(&remote.app, [kept(Some(package(code)))]).await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let show = json!({"jpeg": "one", "says": "a"});
    remote.calls(thread, "show", show.clone()).await.unwrap();
    let at = remote.sees_a_page(thread).await.at;
    let (hidden, hid) = tokio::join!(
        remote.sees(thread, at),
        remote.calls(thread, "hide", Value::Null)
    );
    hid.unwrap();
    assert!(!hidden.is_open);
    remote.calls(thread, "show", show.clone()).await.unwrap();
    let at = remote.sees_a_page(thread).await.at;
    let (after, left) = tokio::join!(
        remote.sees(thread, at),
        remote.calls(thread, "leave", Value::Null)
    );
    left.unwrap();
    assert!(!after.is_open);

    let newer = code.replace("return process.env.PLUGIN_DATA", "return \"newer\"");
    change(&remote.app, [kept(Some(package(&newer)))]).await;
    meh_testing::until(
        async || remote.calls(thread, "show", show.clone()).await,
        |said| said.as_deref() == Ok("newer"),
    )
    .await
    .unwrap();
    change(&remote.app, [kept(None)]).await;
    remote.serves(thread, false).await;
}

impl Remote {
    fn stays_linked(&mut self) {
        self.link = tokio::spawn(link::stay_linked(
            self.client.clone(),
            self.desk.clone(),
            Default::default(),
            |_| {},
        ));
    }

    async fn is_offline(&self) {
        let is_offline = async || !self.net.gateway.index().workers[&self.worker].online;
        meh_testing::until(is_offline, |is_offline| *is_offline).await;
    }

    async fn has_heard_all(&self) {
        let is_heard = async || self.desk.state() == self.net.gateway.index().state;
        meh_testing::until(is_heard, |is_heard| *is_heard).await;
    }

    async fn notes(&self, thread: ThreadId, note: Value) {
        let by = TOY.to_owned();
        let path = format!("/v1/threads/{thread}");
        let note = ThreadCommand::Note { by, note };
        self.app.post::<Value>(&path, &note).await.unwrap();
    }

    fn noted(&self, thread: ThreadId) -> Option<Value> {
        let summary = self.desk.worker().summary(thread).unwrap();
        summary.notes.get(TOY).cloned()
    }

    async fn has_forgotten(&self, threads: &[ThreadId]) {
        let all = async || threads.iter().all(|it| self.noted(*it).is_none());
        meh_testing::until(all, |all| *all).await;
        let listed = async || self.net.gateway.index().threads;
        let is_empty = |all: &BTreeMap<_, meh_link::api::Listed>| {
            threads.iter().all(|it| all[it].summary.notes.is_empty())
        };
        meh_testing::until(listed, is_empty).await;
    }

    fn chosen(&self) -> Option<Value> {
        let state = self.net.gateway.index().state;
        state.projects[&self.project].choices.get(TOY).cloned()
    }

    fn chooses(&self, what: &str) -> Op {
        Op::ProjectChoice {
            id: self.project,
            by: TOY.to_owned(),
            choice: Some(json!(what)),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_extension_kept_goes_when_its_removed_and_only_then() {
    let mut remote = remote().await;
    remote.ready().await;
    change(&remote.app, [kept(Some(package("1")))]).await;
    change(&remote.app, [remote.chooses("acme/calc")]).await;
    let (one, two) = (remote.start("One").await, remote.start("Two").await);
    remote.notes(one, json!(1)).await;
    remote.notes(two, json!(2)).await;
    let archive = json!({"do": "archive"});
    let path = format!("/v1/threads/{two}");
    remote.app.post::<Value>(&path, &archive).await.unwrap();

    for op in [kept(Some(package("2"))), turned(false), turned(true)] {
        change(&remote.app, [op]).await;
        remote.has_heard_all().await;
    }
    assert_eq!(remote.noted(one), Some(json!(1)));
    assert_eq!(remote.noted(two), Some(json!(2)));
    assert_eq!(remote.chosen(), Some(json!("acme/calc")));

    change(&remote.app, [kept(None)]).await;
    remote.has_forgotten(&[one, two]).await;
    assert_eq!(remote.chosen(), None);
    let summary = remote.desk.worker().summary(two).unwrap();
    assert!(summary.archived.is_some());

    change(&remote.app, [kept(Some(package("2")))]).await;
    assert_eq!(remote.chosen(), None);
    remote.notes(one, json!(3)).await;
    remote.link.abort();
    remote.is_offline().await;
    change(&remote.app, [kept(None)]).await;
    change(&remote.app, [kept(Some(package("2")))]).await;
    assert_eq!(remote.noted(one), Some(json!(3)));
    remote.stays_linked();
    remote.has_forgotten(&[one]).await;

    remote.notes(one, json!(4)).await;
    remote.link.abort();
    remote.is_offline().await;
    change(&remote.app, [remote.chooses("acme/web")]).await;
    remote.stays_linked();
    remote.has_heard_all().await;
    assert_eq!(
        remote.noted(one),
        Some(json!(4)),
        "it's forgotten only once"
    );
    assert_eq!(remote.chosen(), Some(json!("acme/web")));
}
