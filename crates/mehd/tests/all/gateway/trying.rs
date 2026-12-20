use super::{
    Net, Remote, change, remote_in, requests::as_if_older, sign_in_to, tracker::Tracker, until,
};
use meh_link::{
    api::{
        ConnectorUse, Index, News,
        connectors::{ConnectorState, TryConnector},
        tools::GetConnectorTools,
    },
    client::{ClientError, Stream},
    shared::McpServer,
};
use meh_proto::{
    event::EventKind,
    id::{ConnectorId, DeviceId},
};
use mehd::{desk::At, gateway::changes::Op};
use serde_json::{Value, json};

const PRETEND: &str = include_str!("../../data/mcp.sh");
const KEY: &str = "ntn-secret-4f2a";
const ONLY_THE_FIRST_WORKS: &str = r#"
    if mkdir taken 2>/dev/null; then exec sh -c "$1" sh new "$PWD/heard"; fi
    echo "reading ./notes.json" >&2
    printf 'Error: \033[31mbad key %s\033[0m\n' "$NOTES_KEY" >&2
    exit 1
"#;

struct Bench {
    remote: Remote,
    id: ConnectorId,
    news: Stream<News>,
    index: Index,
}

impl Bench {
    async fn with(server: McpServer) -> Self {
        let remote = remote_in(Net::new().await).await;
        remote.net.works();
        let (news, index) = remote.ready().await;
        let id = ConnectorId::made_at(1);
        let name = "Notes".to_owned();
        change(&remote.app, [Op::Connector { id, name, server }]).await;
        Self {
            remote,
            id,
            news,
            index,
        }
    }

    async fn check(&self) -> Result<Value, ClientError> {
        let look = format!("/v1/connectors/{}/look", self.id);
        self.remote.app.post(&look, &json!(null)).await
    }

    async fn is_tried(&self) -> ConnectorState {
        let connector = self.id;
        let tried = self.remote.app.ask(TryConnector { connector });
        tried.await.unwrap()
    }

    async fn until_it(&mut self, on: DeviceId, is_so: impl Fn(&ConnectorUse) -> bool) {
        let id = self.id;
        let its = move |index: &Index| index.workers.get(&on)?.connectors.used.get(&id).cloned();
        until(&mut self.news, &mut self.index, |index| {
            its(index).is_some_and(|its| is_so(&its))
        })
        .await;
    }

    fn on(&self, worker: DeviceId) -> &ConnectorUse {
        &self.index.workers[&worker].connectors.used[&self.id]
    }
}

fn has_failed(its: &ConnectorUse) -> bool {
    its.problem.is_some() && its.failed_ms.is_some()
}

fn works(its: &ConnectorUse) -> bool {
    its.problem.is_none() && its.worked_ms.is_some()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_device_that_gets_a_connector_is_asked_and_says_what_happened_there() {
    let mut bench = Bench::with(McpServer::Command {
        command: "sh".into(),
        args: ["-c", ONLY_THE_FIRST_WORKS, "sh", PRETEND]
            .map(str::to_owned)
            .into(),
        secrets: vec!["NOTES_KEY".into()],
    })
    .await;
    let there = bench.remote.worker;
    let secret = json!({"name": "NOTES_KEY", "value": KEY});
    let path = format!("/v1/connectors/{}/secrets", bench.id);
    bench.remote.app.post::<()>(&path, &secret).await.unwrap();

    let here = bench.remote.net.own_desk().own();
    let is_online = |index: &Index| index.workers.get(&here).is_some_and(|its| its.online);
    until(&mut bench.news, &mut bench.index, is_online).await;
    let only_for = |group: Option<&str>| Op::DeviceGroup {
        id: here,
        group: group.map(str::to_owned),
    };
    change(&bench.remote.app, [only_for(Some("Work"))]).await;
    let tried = bench.is_tried().await;
    assert!(tried.trouble.is_empty() && !tried.is_being_tried);
    bench.until_it(there, works).await;
    let described = bench.on(there).described.clone();
    let is_told = |index: &Index| index.connector_tools.get(&bench.id) == Some(&described);
    until(&mut bench.news, &mut bench.index, is_told).await;
    let connector = bench.id;
    let its = bench.remote.app.ask(GetConnectorTools { connector });
    let its = its.await.unwrap();
    let names: Vec<_> = its.tools.iter().map(|tool| &tool.name).collect();
    assert_eq!(names, ["find", "ask", "slow", "grow"]);
    assert_eq!(its.sum, described);
    let older = as_if_older(&bench.remote.net, &bench.remote.app).await;
    assert_eq!(
        older.ask(GetConnectorTools { connector }).await.unwrap(),
        its
    );
    let on_the_other = bench.index.workers[&here].connectors.used.get(&bench.id);
    assert_eq!(on_the_other, None, "it's only for other projects");

    change(&bench.remote.app, [only_for(None)]).await;
    bench.check().await.unwrap_err();
    for worker in [here, there] {
        bench.until_it(worker, has_failed).await;
        let its = bench.on(worker);
        assert_eq!(its.problem.as_deref(), Some("it stopped"));
        assert_eq!(its.printed, "reading ./notes.json\nError: bad key •••");
    }
    assert!(!bench.on(there).tools.is_empty(), "it's what it had before");

    std::fs::remove_dir(bench.remote.net.dir.join("user/taken")).unwrap();
    bench.check().await.unwrap();
    let one_works = |index: &Index| {
        let on = |worker| &index.workers[&worker].connectors.used[&bench.id];
        works(on(here)) != works(on(there))
    };
    until(&mut bench.news, &mut bench.index, one_works).await;
    let written = std::process::Command::new("grep")
        .args(["-rla", KEY])
        .args(["gpu-01", "own"].map(|name| bench.remote.net.dir.join(name)))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&written.stdout), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_threads_calls_say_whether_a_connector_works() {
    let tracker = Tracker::start().await;
    let mut bench = Bench::with(McpServer::Http {
        url: format!("{}/mcp", tracker.at),
        secrets: Default::default(),
        sign_in: true,
    })
    .await;
    sign_in_to(&bench.remote.app, bench.id).await;
    let worker = bench.remote.worker;
    let desk = bench.remote.desk.clone();
    let thread = bench.remote.start("One").await;
    let is_lent = async || desk.mcp_server(thread, &At::called("Notes")).is_ok();
    meh_testing::until(is_lent, |is_lent| *is_lent).await;
    let call = async || {
        let find = json!({"name": "notes_find", "arguments": {}});
        let proxy = desk.proxy();
        proxy
            .agent(&desk, thread, "connectors", "tools/call", find)
            .await
    };
    call().await.unwrap();
    bench.until_it(worker, works).await;

    tracker.seen.lock().unwrap().is_down = true;
    call().await.unwrap_err();
    bench.until_it(worker, has_failed).await;
    let said = bench.on(worker).problem.as_deref();
    assert_eq!(said, Some("it answered with an error, 503"));

    tracker.seen.lock().unwrap().is_down = false;
    tracker.seen.lock().unwrap().repeats_the_token = true;
    let refused = call().await.unwrap_err();
    assert_eq!(refused.message, "no such issue for Bearer •••");
    bench.until_it(worker, works).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_that_was_renewed_meanwhile_is_still_kept_from_an_agent() {
    let tracker = Tracker::start().await;
    let bench = Bench::with(McpServer::Http {
        url: format!("{}/mcp", tracker.at),
        secrets: Default::default(),
        sign_in: true,
    })
    .await;
    sign_in_to(&bench.remote.app, bench.id).await;
    let desk = bench.remote.desk.clone();
    let thread = bench.remote.start("One").await;
    let token = async || desk.mcp_server(thread, &At::called("Notes")).ok()?.token;
    meh_testing::until(token, |it| it.as_deref() == Some("access-1")).await;
    let call = || {
        let desk = desk.clone();
        let find = json!({"name": "notes_find", "arguments": {}});
        async move {
            let proxy = desk.proxy();
            let asked = proxy.agent(&desk, thread, "connectors", "tools/call", find);
            asked.await
        }
    };
    call().await.unwrap();
    tracker.seen.lock().unwrap().repeats_the_token = true;
    let held = tracker.holds("/mcp");
    let late = tokio::spawn(call());
    held.arrives().await;
    bench.remote.net.gateway.renew_sign_ins().await;
    meh_testing::until(token, |it| it.as_deref() == Some("access-2")).await;
    let expected = "no such issue for Bearer •••";
    assert_eq!(call().await.unwrap_err().message, expected);
    held.goes_on();
    assert_eq!(late.await.unwrap().unwrap_err().message, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_server_refuses_keeps_its_lines_for_the_agent_and_never_holds_a_key() {
    let mut bench = Bench::with(McpServer::Command {
        command: "sh".into(),
        args: ["-c", PRETEND, "sh", "blabs", "heard"]
            .map(str::to_owned)
            .into(),
        secrets: vec!["NOTES_KEY".into()],
    })
    .await;
    let secret = json!({"name": "NOTES_KEY", "value": KEY});
    let path = format!("/v1/connectors/{}/secrets", bench.id);
    bench.remote.app.post::<()>(&path, &secret).await.unwrap();
    let desk = bench.remote.desk.clone();
    let thread = bench.remote.start("One").await;
    let is_lent = async || desk.mcp_server(thread, &At::called("Notes")).is_ok();
    meh_testing::until(is_lent, |is_lent| *is_lent).await;
    let call = async |name: &str| {
        let call = json!({"name": format!("notes_{name}"), "arguments": {}});
        let proxy = desk.proxy();
        let asked = proxy.agent(&desk, thread, "connectors", "tools/call", call);
        asked.await
    };
    let refused = call("find").await.unwrap_err();
    let lines = ["Invalid arguments:", "  expected a string", "  bad key •••"];
    assert_eq!(refused.message, lines.join("\n"));

    call("chart").await.unwrap();
    let events = desk.worker().after(thread, 0, 100).unwrap();
    let notes = events.into_iter().filter_map(|event| match event.kind {
        EventKind::Note { text, .. } => Some(text),
        _ => None,
    });
    let said = "Couldn't show Notes's app: Invalid arguments: expected a string bad key •••";
    assert_eq!(notes.collect::<Vec<_>>(), [said]);

    let is_told = |index: &Index| index.connector_tools.contains_key(&bench.id);
    until(&mut bench.news, &mut bench.index, is_told).await;
    let connector = bench.id;
    let its = bench.remote.app.ask(GetConnectorTools { connector });
    let its = its.await.unwrap();
    assert_eq!(its.tools.last().unwrap().about, "Draws as •••");
}
