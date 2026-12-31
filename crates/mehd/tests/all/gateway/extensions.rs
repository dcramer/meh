use super::*;
use crate::runner_updates::pid_is_alive;
use meh_daemon_common::mcp;
use meh_link::{
    api::{
        Button, Frame, Input, Open, Picture, Said, Shows,
        devices::{FollowNews, GetIndex},
        extensions::{Check, DeviceScope, ExtensionOn, ExtensionThere},
        screen::FollowScreen,
    },
    client::Stream,
};
use meh_proto::{
    extension::{CODE, Fix, InFolder, InstalledExtension, MANIFEST, Package, SERVERS, Works},
    ui::View,
};
use mehd::{
    habitat::sandbox::SandboxContext as _,
    local_device::sandbox_host::SandboxHost,
    runner::{CallContext, HostCall as _},
    worker::{Cleanup, UnsavedPolicy},
};

pub(super) const TOY: &str = "own:toy";
const TOOLS: usize = 10;

pub(super) fn package(server: &str) -> Package {
    let its = json!({"command": "node", "args": ["${PLUGIN_ROOT}/toy.mjs"]});
    let servers = json!({"mcpServers": {"toy": its}}).to_string();
    let its_api = json!({"tools.meh": {"api": 11, "name": "Toy", "icon": "box", "server": {"screens": {"name": "Toy", "icon": "box"}}}});
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": its_api});
    Package {
        files: [
            (SERVERS.to_owned(), servers.into()),
            ("toy.mjs".to_owned(), server.into()),
        ]
        .into(),
        ..Package::new(manifest.to_string(), "")
    }
}

pub(super) fn of(thread: ThreadId, takes_video: bool) -> FollowScreen {
    FollowScreen {
        thread,
        by: TOY.to_owned(),
        id: "a".to_owned(),
        takes_video,
        takes_agent: false,
        watch: None,
    }
}

fn is_removed() -> Asks {
    let extension = TOY.to_owned();
    Asks::Set(Change::RemoveExtension { extension })
}

pub(super) async fn pictured(stream: &mut Stream<Shows>) -> Frame {
    match stream.next().await.unwrap() {
        Shows::Frame(frame) => frame,
        other => panic!("a picture, not {other:?}"),
    }
}

fn turned(on: bool) -> Asks {
    let id = TOY.to_owned();
    Asks::Set(Change::TurnExtension { extension: id, on })
}

impl Remote {
    pub(super) async fn has_a_toy(&self) {
        self.ready().await;
        let toy = package(include_str!("toy.mjs"));
        change(&self.app, [Asks::Extension(toy)]).await;
    }

    async fn tidies(&self) {
        let mut never_tried = mehd::local_device::RetryBackoff::default();
        self.local_device
            .tidy_extensions(&mut never_tried)
            .await
            .unwrap();
    }

    pub(super) async fn calls(
        &self,
        thread: ThreadId,
        tool: &str,
        about: Value,
    ) -> Result<String, String> {
        let asked = json!({"name": tool, "arguments": about});
        let mcp_proxy = self.local_device.mcp_proxy();
        let answer = mcp_proxy
            .handle_agent_request(&self.local_device, thread, "toy", "tools/call", asked)
            .await;
        let answer = answer.map_err(|why| why.message)?;
        Ok(answer["content"][0]["text"].as_str().unwrap().to_owned())
    }

    pub(super) async fn follows(
        &self,
        thread: ThreadId,
        takes_video: bool,
    ) -> Option<Stream<Shows>> {
        self.app.follow(of(thread, takes_video)).await.ok()
    }

    async fn sees_a_page(&self, thread: ThreadId) -> (Stream<Shows>, Frame) {
        let open = async || self.opens(thread, 0).await;
        meh_testing::until(open, |open| open.all.iter().any(|it| it.id == "a")).await;
        let mut stream = self.follows(thread, false).await.unwrap();
        let first = pictured(&mut stream).await;
        (stream, first)
    }

    pub(super) async fn opens(&self, thread: ThreadId, after: u64) -> Open {
        self.app.ask(ListScreens { thread, after }).await.unwrap()
    }

    async fn uses(&self, thread: ThreadId, inputs: Vec<Input>) -> Option<Said> {
        let used = UseScreen {
            thread,
            by: TOY.into(),
            id: "a".into(),
            inputs,
            in_turn: None,
        };
        self.app.ask(used).await.unwrap()
    }

    pub(super) async fn serves(&self, thread: ThreadId, is_on: bool) {
        meh_testing::until(
            async || self.local_device.mcp_servers(thread),
            |all| all.iter().any(|name| name == "toy") == is_on,
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extension_brings_tools_and_a_screen_for_as_long_as_it_is_on() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    assert!(remote.follows(thread, false).await.is_none());

    let show = |picture: &str| json!({"picture": picture, "title": "To-dos"});
    let data = remote.calls(thread, "show", show("one")).await.unwrap();
    assert!(data.ends_with(&format!("{thread}/toy")), "{data}");
    assert!(std::path::Path::new(&data).is_dir());
    let (mut screen, first) = remote.sees_a_page(thread).await;
    assert_eq!((&*first.bytes.0, first.width), (&b"\x89PNGone"[..], 1280));

    let heard = remote.calls(thread, "heard", json!({"what": "next"})).await;
    assert_eq!(
        heard.unwrap(),
        r#"[{"screen":"a","do":"watch"},{"screen":"a","do":"next"}]"#
    );
    for next in ["two", "three", "four"] {
        remote.calls(thread, "show", show(next)).await.unwrap();
        let shown = pictured(&mut screen).await.bytes.0;
        assert_eq!(shown, [&b"\x89PNG"[..], next.as_bytes()].concat());
    }

    let text = "hi".to_owned();
    let copied = remote.uses(thread, vec![Input::Text { text }]).await;
    assert_eq!(copied, None);
    let heard = remote.calls(thread, "heard", json!({"what": "text"})).await;
    let heard: Vec<Value> = serde_json::from_str(&heard.unwrap()).unwrap();
    assert!(heard.contains(&json!({"screen": "a", "do": "text", "text": "hi"})));

    for (cut, words) in [(false, Some("words")), (true, None)] {
        let copied = remote.uses(thread, vec![Input::Copy { cut }]).await;
        assert_eq!(copied, words.map(|it| Said::Words(it.into())));
    }

    for (x, words) in [(1., Some("Nose\nA cone")), (0., None)] {
        let pointed = remote
            .uses(
                thread,
                vec![Input::Point {
                    x,
                    y: 2.,
                    clicks: 1,
                    over: false,
                    boxed: false,
                }],
            )
            .await;
        assert_eq!(pointed, words.map(|it| Said::Words(it.into())));
    }

    let over = Input::Point {
        x: 1.,
        y: 2.,
        clicks: 0,
        over: true,
        boxed: true,
    };
    let there = remote.uses(thread, vec![over]).await.unwrap().pointed();
    let area = there.area.unwrap();
    assert_eq!((&*there.said, area.width), ("Nose", 30.));

    let asked = FollowScreen {
        takes_agent: true,
        ..of(thread, false)
    };
    let mut follows = remote.app.follow(asked).await.unwrap();
    pictured(&mut follows).await;
    let moved =
        json!({"picture": "five", "title": "To-dos", "agent": {"x": 4, "y": 5, "clicks": 1}});
    remote.calls(thread, "show", moved).await.unwrap();
    let agent = loop {
        if let Shows::Agent { agent } = follows.next().await.unwrap() {
            break agent;
        }
    };
    assert_eq!((agent.x, agent.y, agent.clicks), (4., 5., 1));
    assert_eq!(pictured(&mut screen).await.bytes.0, b"\x89PNGfive");
    assert!(remote.opens(thread, 0).await.all[0].follow.is_none());

    change(&remote.app, [turned(false)]).await;
    remote.serves(thread, false).await;
    let why = remote.calls(thread, "show", show("three")).await;
    assert!(why.unwrap_err().contains("no server called toy"));
    assert!(screen.next().await.is_err());
    assert!(remote.follows(thread, false).await.is_none());

    change(&remote.app, [turned(true)]).await;
    remote.serves(thread, true).await;
    remote.calls(thread, "show", show("four")).await.unwrap();
    remote.sees_a_page(thread).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn who_takes_video_gets_it_from_a_whole_picture_on() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let show = json!({"picture": "still", "title": "a", "video": true});
    remote.calls(thread, "show", show).await.unwrap();
    let film = async |frames: Value| {
        let sent = remote.calls(thread, "film", json!({"frames": frames}));
        sent.await.unwrap();
    };
    let says = async |stream: &mut Stream<Shows>| {
        let next = pictured(stream).await;
        assert_eq!(next.picture, Picture::H264);
        String::from_utf8(next.bytes.0).unwrap()
    };
    let opened = remote.opens(thread, 0).await;
    assert_eq!(opened.all.len(), 1);

    let mut one = remote.follows(thread, true).await.unwrap();
    let heard = remote
        .calls(thread, "heard", json!({"what": "watch"}))
        .await;
    let watch = r#"{"screen":"a","do":"watch","video":true}"#;
    assert_eq!(heard.unwrap(), format!("[{watch}]"));
    film(json!([["part", false], ["whole", true], ["next", false]])).await;
    assert_eq!(says(&mut one).await, "whole");
    assert_eq!(says(&mut one).await, "next");

    let mut two = remote.follows(thread, true).await.unwrap();
    let heard = remote
        .calls(thread, "heard", json!({"what": "whole"}))
        .await;
    assert_eq!(heard.unwrap(), r#"[{"screen":"a","do":"whole"}]"#);
    film(json!([["late", false], ["again", true]])).await;
    assert_eq!(says(&mut two).await, "again");
    assert_eq!(says(&mut one).await, "late");

    let (_still, first) = remote.sees_a_page(thread).await;
    assert_eq!(
        (first.picture, &*first.bytes.0),
        (Picture::Still, &b"\x89PNGstill"[..])
    );
    drop((one, two));
    let heard = remote
        .calls(thread, "heard", json!({"what": "unwatch"}))
        .await;
    let unwatch = r#"{"screen":"a","do":"unwatch","video":true}"#;
    assert!(heard.unwrap().contains(unwatch));
}

#[tokio::test(flavor = "multi_thread")]
async fn who_looks_away_from_a_screen_finds_little_that_is_old() {
    const FRAME: usize = 64 * 1024;
    const MOST_OLD: usize = 1024 * 1024;
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let film = async |frames: Value| {
        let sent = remote.calls(thread, "film", json!({"frames": frames}));
        sent.await.unwrap();
    };
    let show = json!({"picture": "still", "title": "a", "video": true});
    remote.calls(thread, "show", show).await.unwrap();
    let is_there = async || remote.opens(thread, 0).await;
    meh_testing::until(is_there, |open| !open.all.is_empty()).await;
    let mut looks_away = remote.follows(thread, true).await.unwrap();

    let old = "o".repeat(FRAME);
    film(json!([[old, true]])).await;
    looks_away.next().await.unwrap();
    for _ in 0..100 {
        film(json!([[old, false]])).await;
    }
    let mut late = 0;
    let looks = async {
        while pictured(&mut looks_away).await.bytes.0 != b"now" {
            late += 1;
        }
    };
    let catches_up = async {
        let asked = json!({"what": "whole"});
        remote.calls(thread, "heard", asked).await.unwrap();
        film(json!([["now", true]])).await;
    };
    tokio::join!(looks, catches_up);
    assert!(late * FRAME < MOST_OLD, "{late} old frames");
}

fn is_running(process: &str) -> bool {
    pid_is_alive(process.parse().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_only_runs_for_a_thread_that_uses_it() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let [asks, uses] = [remote.start("One").await, remote.start("Two").await];
    remote.serves(asks, true).await;
    let tools = async |thread| {
        let mcp_proxy = remote.local_device.mcp_proxy();
        let listed = mcp_proxy.handle_agent_request(
            &remote.local_device,
            thread,
            "toy",
            "tools/list",
            json!({}),
        );
        listed.await.unwrap()["tools"].as_array().unwrap().len()
    };
    assert_eq!(tools(asks).await, TOOLS);
    let show = json!({"picture": "one", "title": "a"});
    let data = remote.calls(uses, "show", show).await.unwrap();
    assert_eq!(tools(uses).await, TOOLS);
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
    assert_eq!(tools(later).await, TOOLS);
    assert!(started(later).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_on_the_device_gets_paths_from_the_worktree_and_is_no_part_of_it() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let given = async |about: Value| remote.calls(thread, "given", about).await;
    let read = |said: String| serde_json::from_str::<Value>(&said).unwrap();
    let habitat = remote.local_device.worker().habitat(thread).unwrap();
    let worktree = habitat.work_dir().canonicalize().unwrap();
    let name = worktree.file_name().unwrap().to_str().unwrap();

    let said = read(given(json!({"app": "build/Toy.app"})).await.unwrap());
    let there = json!({"about": {"app": "build/Toy.app"}, "in": worktree, "worktree": name});
    assert_eq!(said, there, "one with its thread finds its own way");

    let mut state = remote.local_device.state();
    let kept = state.extensions.get_mut(TOY).unwrap();
    let its = Package {
        manifest:
            json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {"api": 11, "name": "Toy", "server": {"runs_on": "host"}}}})
                .to_string()
                .into(),
        ..kept.package().unwrap()
    };
    let (installation, on_since_ms) = (kept.installation.take(), kept.on_since_ms);
    *kept = InstalledExtension::without_files(&its).with_files_of(&its);
    (kept.installation, kept.on_since_ms) = (installation, on_since_ms);
    let (session, _reports) = remote.local_device.open(None).await;
    let order = json!({"id": 1, "device": null, "what": "state", "state": state});
    session
        .handle_request(serde_json::from_value(order).unwrap())
        .await;

    let app = worktree.join("build/Toy.app");
    std::fs::create_dir_all(&app).unwrap();
    let said = given(json!({"app": "build/Toy.app", "note": "build/Toy.app"}));
    let said = read(said.await.unwrap());
    let about = json!({"app": app, "note": "build/Toy.app"});
    assert_eq!((&said["about"], &said["worktree"]), (&about, &json!(name)));
    let data = std::path::Path::new(said["in"].as_str().unwrap());
    assert!(data.ends_with(format!("{thread}/toy")), "{data:?}");

    let left_out = json!({"app": "", "url": "https://example.com"});
    let said = read(given(left_out.clone()).await.unwrap());
    assert_eq!(said["about"], left_out);

    let why = given(json!({"app": "none"})).await.unwrap_err();
    assert_eq!(why, "there's no file none");
    let key = Hidden("sk-1234".to_owned());
    let files = remote.local_device.home().files();
    let key = files.save_secret(thread, "KEY", &key, crate::place::now_ms() + 60_000);
    let why = given(json!({"app": key.unwrap()})).await.unwrap_err();
    assert_eq!(why, "a key the person gave you stays in its file");
    let why = given(json!({"app": 1})).await.unwrap_err();
    assert_eq!(why, "app has to be text");
    let mcp_proxy = remote.local_device.mcp_proxy();
    let listed = mcp_proxy.handle_agent_request(
        &remote.local_device,
        thread,
        "toy",
        "tools/list",
        json!({}),
    );
    let listed = listed.await.unwrap().to_string();
    assert!(listed.contains("given") && !listed.contains("takes"));
}

const LISTS_TOOLS: &str = r#"
import { createInterface } from "node:readline";
const inputSchema = { type: "object" };
const answers = {
  initialize: { protocolVersion: "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "lists", version: "1" } },
  "tools/list": { tools: process.argv.slice(2).map((name) => ({ name, inputSchema })) },
};
createInterface({ input: process.stdin }).on("line", (line) => {
  const { id, method } = JSON.parse(line);
  if (id !== undefined) console.log(JSON.stringify({ jsonrpc: "2.0", id, result: answers[method] ?? {} }));
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_step_finds_its_tool_also_when_its_agent_spells_it_as_an_identifier() {
    const SERVER: &str = "ios-simulator";
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    let names = ["take-screenshot", "files.list", "a-b", "a.b", "c-d", "c_d"];
    let args: Vec<_> = ["${PLUGIN_ROOT}/lists.mjs"]
        .into_iter()
        .chain(names)
        .collect();
    let servers = json!({"mcpServers": {SERVER: {"command": "node", "args": args}}}).to_string();
    let its_api = json!({"tools.meh": {"api": 11, "name": "Simulator", "icon": "box"}});
    let manifest = json!({"name": "simulator", "description": "A phone", "extensions": its_api});
    let simulator = Package {
        files: [
            (SERVERS.to_owned(), servers.into()),
            ("lists.mjs".to_owned(), LISTS_TOOLS.into()),
        ]
        .into(),
        ..Package::new(manifest.to_string(), "")
    };
    let connector = Asks::Connector {
        id: ConnectorId::made_at(1),
        name: "Google Drive".into(),
        server: McpServer::Command {
            command: "sh".into(),
            args: ["-c", mcp::TEST_MCP_SERVER_SCRIPT, "sh", "old", "heard"]
                .map(str::to_owned)
                .into(),
            secrets: vec![],
        },
    };
    change(&remote.app, [Asks::Extension(simulator), connector]).await;
    let thread = remote.start("One").await;
    let local_device = &remote.local_device;
    let mcp_proxy = local_device.mcp_proxy();
    let served = async || local_device.mcp_servers(thread);
    let both = |all: &Vec<String>| {
        [SERVER, CONNECTORS]
            .iter()
            .all(|it| all.iter().any(|name| name == it))
    };
    meh_testing::until(served, both).await;
    for server in [SERVER, CONNECTORS] {
        let listed =
            mcp_proxy.handle_agent_request(local_device, thread, server, "tools/list", json!({}));
        listed.await.unwrap();
    }

    let found = |server: &str, tool: &str| {
        let its = mcp_proxy.resolve_tool_source(local_device, thread, server, tool);
        its.map(|(_, tool)| tool)
    };
    let all = [
        (SERVER, "take-screenshot", Some("take-screenshot")),
        (SERVER, "take_screenshot", Some("take-screenshot")),
        (SERVER, "files_list", Some("files.list")),
        (SERVER, "a_b", None),
        (SERVER, "c_d", Some("c_d")),
        (SERVER, "take_screen", None),
        ("ios_simulator", "take_screenshot", None),
        (CONNECTORS, "google-drive_find", Some("find")),
        (CONNECTORS, "google_drive_find", Some("find")),
        (CONNECTORS, "google_drive_fin", None),
    ];
    let expected = all.map(|(server, tool, its)| (server, tool, its.map(str::to_owned)));
    assert_eq!(
        all.map(|(server, tool, _)| (server, tool, found(server, tool))),
        expected
    );
}

async fn panel_read(remote: &Remote, thread: ThreadId, panel: &str) -> Value {
    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let (context, asked) = (CallContext::default(), json!({"panel": panel}));
    let read = tools.call(thread, context, "panel_read".to_owned(), asked);
    read.await["content"].take()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reads_that_a_folder_is_gone_as_the_person_sees_it() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("One").await;
    let worker = remote.local_device.worker();
    settled(worker).await;
    worker.archive(thread, Archived::ByHand).await.unwrap();
    let removed = worker.clean(thread, None, UnsavedPolicy::SaveAll).await;
    assert_eq!(removed.unwrap(), Cleanup::Removed);
    let gone = View::no_folder().to_plain_text();
    for panel in ["Terminal", "Files", "Changes"] {
        let read = panel_read(&remote, thread, panel).await;
        let parsed: Value = serde_json::from_str(read[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(parsed["content"], gone, "{panel}: {parsed}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reads_a_panel_also_where_its_program_may_not_run() {
    let remote = remote().await;
    remote.ready().await;
    let panel = json!({"api": 11, "panel": {"name": "Toys", "icon": "box"}});
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": panel}});
    let code = r#"import { extension, ui } from "meh";
export default extension({ panel: { render: () => ui.text("3 toys") } });"#;
    let its = Package {
        files: package(include_str!("toy.mjs")).files,
        ..Package::new(manifest.to_string(), code)
    };
    change(&remote.app, [Asks::Extension(its)]).await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let nowhere = Change::RunExtensionOn {
        extension: TOY.to_owned(),
        from: DeviceScope::EVERY,
        runs_on: DeviceScope::only([]),
    };
    change(&remote.app, [Asks::Set(nowhere)]).await;
    remote.serves(thread, false).await;
    let read = panel_read(&remote, thread, "Toys").await;
    let text = read[0]["text"].as_str().unwrap();
    assert!(text.contains("3 toys"), "{text}");

    change(&remote.app, [turned(false)]).await;
    let reads = async || panel_read(&remote, thread, "Toys").await[0]["text"].to_string();
    meh_testing::until(reads, |text| !text.contains("3 toys")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_thing_a_server_has_open_is_a_screen_of_its_own() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let [thread, other] = [remote.start("One").await, remote.start("Two").await];
    remote.serves(thread, true).await;
    let titles = |open: &Open| {
        let all = open.all.iter().map(|it| format!("{} {}", it.id, it.title));
        all.collect::<Vec<_>>()
    };
    let show = |id: &str, title: &str| json!({"picture": id, "title": title, "id": id});
    let next = async |after, tool: &'static str, about| {
        let (open, done) = tokio::join!(
            remote.opens(thread, after),
            remote.calls(thread, tool, about)
        );
        done.unwrap();
        open
    };
    let one = next(0, "show", show("a", "To-dos")).await;
    assert_eq!(titles(&one), ["a To-dos"]);
    assert_eq!(one.all[0].by, TOY);
    let two = next(one.at, "show", show("b", "Docs")).await;
    assert_eq!(titles(&two), ["a To-dos", "b Docs"]);
    let renamed = next(two.at, "show", show("a", "2 to-dos")).await;
    assert_eq!(titles(&renamed), ["a 2 to-dos", "b Docs"]);
    let (mut screen, first) = remote.sees_a_page(thread).await;
    assert_eq!(first.bytes.0, b"\x89PNGa", "not what b shows");
    let watched = async || {
        let watched = remote.calls(thread, "heard", json!({"what": "watch"}));
        watched.await.unwrap()
    };
    watched().await;
    let changes = async {
        watched().await;
        let newer = json!({"picture": "c", "title": "Docs", "id": "b"});
        remote.calls(thread, "show", newer).await.unwrap()
    };
    let (read, _) = tokio::join!(panel_read(&remote, thread, "Docs"), changes);
    let parsed: Value = serde_json::from_str(read[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(parsed["panel"], "Docs", "{parsed}");
    assert_eq!(
        (&read[1]["type"], &read[1]["data"]),
        (&json!("image"), &json!("iVBOR2M="))
    );

    let shut = next(remote.opens(thread, 0).await.at, "hide", json!({"id": "a"})).await;
    assert_eq!(titles(&shut), ["b Docs"]);
    assert!(screen.next().await.is_err());
    let ended = next(shut.at, "leave", Value::Null).await;
    assert!(ended.all.is_empty());
    remote.calls(thread, "who", Value::Null).await.unwrap();
    assert_eq!(remote.opens(other, 1).await, Open::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_has_its_own_buttons_and_address_and_hears_when_they_are_used() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let at = "http://localhost:3000/";
    let button = json!({"id": "more", "name": "More", "icon": "ellipsis", "on": true, "choices": [{"id": "off", "name": "Turn off"}, {"id": "ask", "name": "Render it", "say": "Render this"}]});
    let show = json!({"picture": "one", "title": "a", "address": at, "looks": true, "points": true, "buttons": [button]});
    remote.calls(thread, "show", show).await.unwrap();
    let open = remote.opens(thread, 0).await;
    let button: Button = serde_json::from_value(button).unwrap();
    assert_eq!(open.all[0].address.as_deref(), Some(at));
    assert_eq!(open.all[0].buttons, [button]);
    assert!(open.all[0].looks && open.all[0].points);

    let press = Input::Press {
        button: "more".into(),
        choice: Some("off".into()),
    };
    let to = "http://localhost:4000/".to_owned();
    remote.uses(thread, vec![press, Input::Go { to }]).await;
    let heard = remote.calls(thread, "heard", json!({"what": "go"})).await;
    assert_eq!(
        heard.unwrap(),
        r#"[{"screen":"a","do":"press","button":"more","choice":"off"},{"screen":"a","do":"go","to":"http://localhost:4000/"}]"#
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_sees_and_uses_what_an_agent_has_open() {
    let mut remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    remote.app = remote.net.join("phone", DeviceKind::Phone).await;
    let show = json!({"picture": "one", "title": "To-dos"});
    remote.calls(thread, "show", show).await.unwrap();

    let (_screen, first) = remote.sees_a_page(thread).await;
    assert_eq!(first.bytes.0, b"\x89PNGone");
    let text = "hi".to_owned();
    remote.uses(thread, vec![Input::Text { text }]).await;
    let heard = remote.calls(thread, "heard", json!({"what": "text"})).await;
    assert!(heard.unwrap().contains(r#""text":"hi""#));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_used_is_in_the_conversation_with_a_picture() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().track_screen_usage());
    change(
        &remote.app,
        [Asks::Extension(package(include_str!("toy.mjs")))],
    )
    .await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let kept = async || {
        let events = remote.local_device.worker().after(thread, 0, 1000).unwrap();
        let kept = events.into_iter().filter_map(|event| match event.kind {
            EventKind::ScreenUsed {
                by,
                id,
                title,
                about,
                content,
            } => {
                assert_eq!((&*by, &*about), (TOY, "localhost"));
                assert!(matches!(&content[..], [Block::Image { mime, .. }] if mime == "image/png"));
                Some(format!("{id} {title}"))
            }
            _ => None,
        });
        kept.collect::<Vec<_>>()
    };
    let show = |id: &str, title: &str, used: u64| json!({"picture": id, "title": title, "id": id, "about": "localhost", "used": used});
    remote
        .calls(thread, "show", show("b", "Docs", 0))
        .await
        .unwrap();
    remote
        .calls(thread, "show", show("a", "To-dos", 1))
        .await
        .unwrap();
    meh_testing::until(kept, |all| *all == ["a To-dos"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_takes_over_and_a_screen_that_ends_is_closed() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let code = include_str!("toy.mjs");
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let show = json!({"picture": "one", "title": "a"});
    remote.calls(thread, "show", show.clone()).await.unwrap();
    let (mut screen, _) = remote.sees_a_page(thread).await;
    remote.calls(thread, "hide", Value::Null).await.unwrap();
    assert!(screen.next().await.is_err());
    remote.calls(thread, "show", show.clone()).await.unwrap();
    let (mut screen, _) = remote.sees_a_page(thread).await;
    let webp = json!({"screen": "a", "picture": "UklGRg==", "width": 1, "height": 1});
    remote.calls(thread, "works", webp).await.unwrap();
    assert!(screen.next().await.is_err());

    let newer = code.replace("return process.env.PLUGIN_DATA", "return \"newer\"");
    change(&remote.app, [Asks::Extension(package(&newer))]).await;
    meh_testing::until(
        async || remote.calls(thread, "show", show.clone()).await,
        |said| said.as_deref() == Ok("newer"),
    )
    .await
    .unwrap();
    change(&remote.app, [is_removed()]).await;
    remote.serves(thread, false).await;
}

impl Remote {
    async fn has_heard_all(&self) {
        let without_files = |mut state: State| {
            for kept in state.extensions.values_mut() {
                let Some(package) = kept.package() else {
                    continue;
                };
                let (installation, on_since_ms) = (kept.installation.take(), kept.on_since_ms);
                *kept = InstalledExtension::without_files(&package);
                (kept.installation, kept.on_since_ms) = (installation, on_since_ms);
            }
            state
        };
        let told = || State {
            extension_facts: None,
            ..self.net.gateway.index().state
        };
        let is_heard = async || without_files(self.local_device.state()) == told();
        meh_testing::until(is_heard, |is_heard| *is_heard).await;
    }

    async fn notes(&self, thread: ThreadId, note: Value) {
        let by = TOY.to_owned();
        self.app.ask(KeepNote { thread, by, note }).await.unwrap();
    }

    fn noted(&self, thread: ThreadId) -> Option<Value> {
        let summary = self.local_device.worker().summary(thread).unwrap();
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

    fn chooses(&self, what: &str) -> Asks {
        Asks::Set(Change::ProjectChoice {
            project: self.project,
            by: TOY.to_owned(),
            choice: Some(json!(what)),
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_extension_kept_goes_when_its_removed_and_only_then() {
    let mut remote = remote().await;
    remote.ready().await;
    change(&remote.app, [Asks::Extension(package("1"))]).await;
    change(&remote.app, [remote.chooses("acme/calc")]).await;
    let (one, two) = (remote.start("One").await, remote.start("Two").await);
    remote.notes(one, json!(1)).await;
    remote.notes(two, json!(2)).await;
    let archive = ArchiveThread { thread: two };
    remote.app.ask(archive).await.unwrap();

    change(&remote.app, [Asks::Extension(package("2"))]).await;
    remote.has_heard_all().await;
    assert_eq!(remote.noted(one), Some(json!(1)));
    assert_eq!(remote.noted(two), Some(json!(2)));
    assert_eq!(remote.chosen(), Some(json!("acme/calc")));

    change(&remote.app, [turned(false)]).await;
    remote.has_forgotten(&[one, two]).await;
    assert_eq!(remote.chosen(), None);
    change(&remote.app, [turned(true), is_removed()]).await;
    let summary = remote.local_device.worker().summary(two).unwrap();
    assert!(summary.archived.is_some());

    change(&remote.app, [Asks::Extension(package("2"))]).await;
    assert_eq!(remote.chosen(), None);
    remote.notes(one, json!(3)).await;
    remote.link.abort();
    remote.is_offline().await;
    change(&remote.app, [is_removed()]).await;
    change(&remote.app, [Asks::Extension(package("2"))]).await;
    assert_eq!(remote.noted(one), Some(json!(3)));
    load::comes_back(&mut remote);
    remote.has_forgotten(&[one]).await;

    remote.notes(one, json!(4)).await;
    remote.link.abort();
    remote.is_offline().await;
    change(&remote.app, [remote.chooses("acme/web")]).await;
    load::comes_back(&mut remote);
    remote.has_heard_all().await;
    assert_eq!(
        remote.noted(one),
        Some(json!(4)),
        "it's forgotten only once"
    );
    assert_eq!(remote.chosen(), Some(json!("acme/web")));
}

fn with_a_large_folder(version: &str) -> Package {
    let its = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {"api": 18, "name": "Toy"}}});
    let toy = include_str!("toy.mjs");
    let imports = format!("import {{ version }} from './lib/version.mjs';\n{toy}");
    let says = format!("{imports}\nObject.assign(tools, {{ who: () => version }});\n");
    let mut toy = Package {
        manifest: its.to_string().into(),
        ..package(&says)
    };
    let padding = "/".repeat(Package::LARGEST_SENT_WHOLE);
    let lib = format!("export const version = '{version}';\n{padding}\n");
    toy.files.insert("lib/version.mjs".to_owned(), lib.into());
    toy
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_folder_is_fetched_and_the_old_one_runs_until_the_new_one_is_there() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow_extensions());
    let mut small = with_a_large_folder("1");
    let lib = "export const version = '1';\n";
    small.files.insert("lib/version.mjs".to_owned(), lib.into());
    change(&remote.app, [Asks::Extension(small)]).await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let who = || remote.calls(thread, "who", Value::Null);
    assert_eq!(who().await.unwrap(), "1");

    let code = remote.local_device.home().code_of_extensions().join("toy");
    for (before, version) in [("1", "2"), ("2", "3")] {
        let newer = with_a_large_folder(version);
        let in_the_way = code.join(newer.mark());
        std::fs::write(&in_the_way, "").unwrap();
        change(&remote.app, [Asks::Extension(newer.clone())]).await;
        let failed = |there: &ExtensionThere| matches!(there.check, Check::Failed { .. });
        meh_testing::until(async || remote.there(), failed).await;
        let given = remote.local_device.state().extensions[TOY]
            .package()
            .unwrap();
        assert_eq!(given.files.keys().collect::<Vec<_>>(), [SERVERS]);
        assert_eq!(given.mark(), newer.mark());
        assert_eq!(who().await.unwrap(), before, "the new one isn't there yet");
        let index = remote.net.gateway.index();
        let shown = index.extension(TOY);
        let its = &shown.on[&remote.worker];
        assert!(its.is.is_ready() && matches!(its.check, Check::Failed { .. }));

        std::fs::remove_file(in_the_way).unwrap();
        remote.checks_again(Works::READY, true).await;
        let is_newer = |says: &Result<String, String>| says.as_deref() == Ok(version);
        let _ = meh_testing::until(who, is_newer).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_needs_a_mac_only_brings_its_tools_there() {
    let remote = remote().await;
    remote.ready().await;
    let needs = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {"api": 11, "name": "Toy", "server": {"platform": "mac"}}}});
    let toy = Package {
        manifest: needs.to_string().into(),
        ..package(include_str!("toy.mjs"))
    };
    change(&remote.app, [Asks::Extension(toy)]).await;
    remote.has_heard_all().await;
    let thread = remote.start("One").await;
    let is_mac = cfg!(target_os = "macos");
    remote.serves(thread, is_mac).await;
}

fn checking(code: &str) -> Package {
    let its = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {"api": 11, "name": "Toy", "server": {"check": true}}}});
    Package {
        manifest: its.to_string().into(),
        ..package(code)
    }
}

impl Remote {
    fn there(&self) -> ExtensionThere {
        let index = self.net.gateway.index();
        let there = index.workers[&self.worker].extensions.checked.clone();
        there
            .and_then(|mut all| all.remove(TOY))
            .unwrap_or_default()
    }

    async fn is_tagged(&self, is: bool) {
        let tagged = async || {
            let index = self.net.gateway.index();
            index.tags_of(self.worker).contains("toy:ready")
        };
        meh_testing::until(tagged, |tagged| *tagged == is).await;
    }

    async fn checks_again(&self, works: Works, is_over: bool) {
        let path = format!("/v2/devices/{}/extensions/{TOY}/check", self.worker);
        let _: Value = self.app.post(&path, &json!({})).await.unwrap();
        let is = |there: &ExtensionThere| match &there.check {
            Check::Over => is_over && there.works == works,
            Check::Failed { .. } => !is_over && there.works == works,
            _ => false,
        };
        meh_testing::until(async || self.there(), is).await;
    }

    fn answers(&self, words: &str) {
        let all = self.local_device.home().extensions();
        std::fs::write(all.join("answer"), words).unwrap();
    }
}

fn lacks(what: &str) -> Works {
    let (what, fix) = (what.to_owned(), Fix::default());
    Works::Missing { what, fix }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_tagged_for_as_long_as_what_one_needs_is_there() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow_extensions());
    let code = include_str!("toy.mjs");
    change(&remote.app, [Asks::Extension(checking(code))]).await;
    remote.is_tagged(true).await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let about = json!({"tag": "toy:ready"});
    let list = async || soon(tools.run(thread, "device_list", about.clone())).await;
    assert!(list().await.unwrap().contains("toy:ready"));

    remote.answers("broken");
    remote.checks_again(Works::READY, false).await;
    remote.is_tagged(true).await;

    remote.answers(r#"{"missing": "a wheel"}"#);
    remote.checks_again(lacks("a wheel"), true).await;
    remote.is_tagged(false).await;
    remote.serves(thread, false).await;
    let listed = match list().await {
        Ok(listed) => listed,
        Err(why) => format!("{why:?}"),
    };
    assert!(listed.contains(r#""toy":"a wheel""#), "{listed}");

    let sandbox_host = Arc::<SandboxHost>::default();
    sandbox_host.connect(remote.local_device.clone());
    assert!(sandbox_host.extension_read_paths(thread).is_empty());
    remote.answers(r#"{"ready": true, "reads": ["/opt/toy"]}"#);
    remote.checks_again(Works::READY, true).await;
    assert_eq!(
        sandbox_host.extension_read_paths(thread),
        [PathBuf::from("/opt/toy")]
    );
    remote.is_tagged(true).await;
    remote.serves(thread, true).await;
    let gone = json!({"missing": "a wheel"});
    remote.calls(thread, "works", gone).await.unwrap();
    remote.is_tagged(false).await;

    change(&remote.app, [turned(false)]).await;
    remote.has_heard_all().await;
    change(&remote.app, [turned(true)]).await;
    remote.is_tagged(true).await;

    remote.answers(r#"{"missing": "a wheel"}"#);
    let asked = json!({"prompt": "Try it", "on": "toy:ready"});
    let refused = soon(tools.run(thread, "thread_start", asked)).await;
    let refused = format!("{:?}", refused.unwrap_err());
    assert!(refused.contains("toy needs a wheel there"), "{refused}");
    remote.is_tagged(false).await;

    let first = remote.there().installation;
    change(&remote.app, [is_removed()]).await;
    let is_gone = |there: &ExtensionThere| *there == ExtensionThere::default();
    meh_testing::until(async || remote.there(), is_gone).await;
    remote.answers(r#"{"ready": true, "but": "Slow"}"#);
    change(&remote.app, [Asks::Extension(checking(code))]).await;
    remote.is_tagged(true).await;
    let again = remote.there().installation;
    assert!(first.is_some() && again.is_some() && first != again);
    remote.serves(thread, true).await;
    let show = json!({"picture": "one", "title": "To-dos"});
    let data = remote.calls(thread, "show", show).await.unwrap();
    let its = format!("toy.{}", again.unwrap());
    assert!(data.ends_with(&its), "{data}");
    let index = remote.net.gateway.index();
    let lacks = |by| index.what_a_screen_lacks(thread, by);
    assert_eq!(
        (lacks(TOY).as_deref(), lacks("other")),
        (Some("Slow"), None)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_isnt_chosen_loses_its_tools_and_its_tag_until_it_is_again() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow_extensions());
    let toy = checking(include_str!("toy.mjs"));
    change(&remote.app, [Asks::Extension(toy)]).await;
    remote.is_tagged(true).await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let ticks = |on: bool| {
        let (every, nowhere) = (DeviceScope::EVERY, DeviceScope::only([]));
        let (from, runs_on) = match on {
            true => (nowhere, every),
            false => (every, nowhere),
        };
        Asks::Set(Change::RunExtensionOn {
            extension: TOY.to_owned(),
            from,
            runs_on,
        })
    };
    change(&remote.app, [ticks(false)]).await;
    remote.is_tagged(false).await;
    remote.serves(thread, false).await;
    let state = remote.net.gateway.index();
    let state = state.extension(TOY).into_owned();
    assert_eq!(state.is_on(remote.worker), &ExtensionOn::NotChosen);
    assert!(!state.needs_setup && state.works_nowhere.is_none());

    change(&remote.app, [ticks(true)]).await;
    remote.is_tagged(true).await;
    remote.serves(thread, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_asks_to_cleans_up_once_its_data_goes() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let mut data = vec![];
    for title in ["Archived", "Removed", "Never asks", "Finished"] {
        let thread = remote.start(title).await;
        remote.serves(thread, true).await;
        let show = json!({"picture": "one", "title": "a"});
        let its = remote.calls(thread, "show", show).await.unwrap();
        data.push((thread, PathBuf::from(its)));
    }
    let [
        (archived, first),
        (_, second),
        (_, third),
        (finished, fourth),
    ] = data.try_into().unwrap();
    let all = first.ancestors().nth(3).unwrap().to_owned();
    let cleaned = || std::fs::read_to_string(all.join("cleaned")).unwrap_or_default();
    std::fs::write(first.join("clean-up"), "").unwrap();
    std::fs::write(second.join("clean-up"), "").unwrap();
    remote.tidies().await;
    assert_eq!(cleaned(), "");

    let archive = ArchiveThread { thread: archived };
    remote.app.ask(archive).await.unwrap();
    remote.tidies().await;
    assert_eq!(cleaned(), format!("{}\n", first.display()));
    assert!(!first.exists() && second.exists() && all.join("cache/toy").is_dir());

    let asks = fourth.join("clean-up");
    std::fs::write(&asks, "").unwrap();
    let worker = remote.local_device.worker();
    let makes_room = async || {
        worker
            .clean(finished, None, UnsavedPolicy::SaveAll)
            .await
            .unwrap()
    };
    meh_testing::until(makes_room, |it| *it == Cleanup::Removed).await;
    remote.tidies().await;
    remote.tidies().await;
    let two = format!("{}\n{}\n", first.display(), fourth.display());
    assert_eq!(cleaned(), two, "once, when its worktree went");
    assert!(fourth.exists() && !asks.exists());

    change(&remote.app, [is_removed()]).await;
    remote.has_heard_all().await;
    remote.tidies().await;
    assert_eq!(cleaned(), format!("{two}{}\n", second.display()));
    assert!(!second.exists() && !third.exists() && !fourth.exists());
    assert!(!all.join("cache/toy").exists());
}

#[tokio::test]
async fn what_an_extension_couldnt_clean_up_is_tried_again() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("Archived").await;
    remote.serves(thread, true).await;
    let show = json!({"picture": "one", "title": "a"});
    let data = PathBuf::from(remote.calls(thread, "show", show).await.unwrap());
    let made = meh_testing::TestDir::new();
    std::fs::write(data.join("clean-up"), made.display().to_string()).unwrap();
    let cleaned = data.ancestors().nth(3).unwrap().join("cleaned");
    let times = || std::fs::read_to_string(&cleaned).unwrap().lines().count();

    remote.app.ask(ArchiveThread { thread }).await.unwrap();
    change(&remote.app, [is_removed()]).await;
    remote.has_heard_all().await;
    let mut backoff = mehd::local_device::RetryBackoff::default();
    for _ in 0..2 {
        remote
            .local_device
            .tidy_extensions(&mut backoff)
            .await
            .unwrap();
        assert_eq!(times(), 1, "not again right away");
        assert!(data.join("clean-up").exists(), "so it still counts");
    }

    std::fs::remove_dir_all(&*made).unwrap();
    remote.tidies().await;
    assert_eq!(times(), 2);
    assert!(!data.exists());
}

struct Trial {
    remote: Remote,
    thread: ThreadId,
    folder: PathBuf,
}

impl Trial {
    async fn new() -> Self {
        let remote = remote().await;
        remote.ready().await;
        tokio::spawn(remote.local_device.clone().follow_trials());
        let thread = remote.start("One").await;
        let folder = remote
            .local_device
            .worker()
            .habitat(thread)
            .unwrap()
            .work_dir();
        let trial = Self {
            folder: folder.join("panels/toy"),
            remote,
            thread,
        };
        trial.writes(&package(include_str!("toy.mjs")));
        trial.says_it_works().await;
        trial
    }

    fn writes(&self, package: &Package) {
        let main = [(MANIFEST, &package.manifest), (CODE, &package.code)];
        let files = package.files.iter().map(|(path, text)| (&**path, text));
        for (path, text) in main.into_iter().chain(files) {
            let path = self.folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &**text).unwrap();
        }
    }

    async fn in_the_app(&self) -> InFolder {
        let look = |look| {
            let (app, thread) = (self.remote.app.clone(), self.thread);
            async move { app.ask(LookInFolder { thread, look }).await }
        };
        InFolder::look("panels/toy", look).await.unwrap()
    }

    async fn says_it_works(&self) -> String {
        let tried = self
            .remote
            .local_device
            .try_extension(self.thread, "panels/toy");
        tried.await.unwrap().text
    }

    async fn agrees_as(&self, client: &Client, mark: String) -> Result<(), String> {
        let thread = self.thread;
        let agreed = client.ask(LetTrialRun { thread, mark }).await;
        agreed.map_err(|error| error.to_string())
    }

    async fn agrees(&self) {
        let mark = self.in_the_app().await.package().unwrap().mark();
        self.agrees_as(&self.remote.app, mark).await.unwrap();
    }

    fn has_agreed(&self) -> bool {
        let summary = self
            .remote
            .local_device
            .worker()
            .summary(self.thread)
            .unwrap();
        summary.trying.is_some_and(|it| it.agreed.is_some())
    }

    async fn who(&self) -> Result<String, String> {
        self.remote.calls(self.thread, "who", Value::Null).await
    }

    async fn lists_its_tools(&self) {
        let local_device = &self.remote.local_device;
        let listing = local_device.mcp_proxy().handle_agent_request(
            local_device,
            self.thread,
            "toy",
            "tools/list",
            json!({}),
        );
        assert_eq!(
            listing.await.unwrap()["tools"].as_array().unwrap().len(),
            TOOLS
        );
    }

    async fn stops(&self, pid: &str) {
        meh_testing::until(async || is_running(pid), |is_running| !is_running).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tried_program_can_import_a_file_beside_it_and_a_change_to_that_asks_again() {
    let trial = Trial::new().await;
    trial.writes(&with_a_large_folder("1"));
    std::fs::create_dir_all(trial.folder.join("test")).unwrap();
    std::fs::write(trial.folder.join("test/data.json"), "{}").unwrap();
    std::fs::write(trial.folder.join("icon.png"), [0x89, 0x50, 0, 0xff]).unwrap();
    trial.says_it_works().await;
    let package = trial.in_the_app().await.package().unwrap();
    let files: Vec<_> = package.files.keys().map(String::as_str).collect();
    assert_eq!(files, ["lib/version.mjs", SERVERS, "toy.mjs"]);
    trial.agrees().await;
    assert_eq!(trial.who().await.unwrap(), "1");
    std::fs::write(trial.folder.join("lib/version.mjs"), "").unwrap();
    meh_testing::until(async || trial.has_agreed(), |agreed| !agreed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tried_server_starts_only_once_somebody_at_the_app_agreed_to_exactly_that() {
    let trial = Trial::new().await;
    let (remote, thread) = (&trial.remote, trial.thread);
    let said = trial.says_it_works().await;
    assert!(said.contains("Its tools aren't on"), "{said}");
    let ran = trial.folder.join("ran");
    let code = format!("require('fs').writeFileSync({ran:?}, '');");
    std::fs::write(trial.folder.join("toy.mjs"), code).unwrap();
    assert!(trial.who().await.is_err());
    assert_eq!(
        remote.local_device.mcp_servers(thread),
        [meh_link::servers::ARTIFACTS]
    );
    trial.writes(&package(include_str!("toy.mjs")));

    let mark = trial.in_the_app().await.package().unwrap().mark();
    let script = remote.net.join("script", DeviceKind::Script).await;
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    for other in [&script, &phone, &remote.client] {
        assert!(trial.agrees_as(other, mark.clone()).await.is_err());
    }
    let by_nobody = remote.local_device.let_run(thread, &mark, None).await;
    assert!(
        by_nobody
            .unwrap_err()
            .contains("this device can't agree to that")
    );
    let why = trial.agrees_as(&remote.app, "0f".into()).await;
    assert!(why.unwrap_err().contains("it changed while you looked"));
    assert!(!trial.has_agreed() && trial.who().await.is_err());
    assert!(!ran.exists());

    trial.agrees().await;
    assert_eq!(
        remote.local_device.mcp_servers(thread),
        [meh_link::servers::ARTIFACTS, "toy"]
    );
    trial.who().await.unwrap();
    let said = trial.says_it_works().await;
    assert!(said.contains("They agreed to its tools"), "{said}");
    let other = remote.start("Two").await;
    assert_eq!(
        remote.local_device.mcp_servers(other),
        [meh_link::servers::ARTIFACTS]
    );
    assert!(remote.calls(other, "who", Value::Null).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tried_one_has_no_server_at_an_address_until_its_kept() {
    let trial = Trial::new().await;
    let (remote, thread) = (&trial.remote, trial.thread);
    let its_api = json!({"tools.meh": {"api": 11, "name": "Toy", "icon": "box"}});
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": its_api});
    let at = json!({"mcpServers": {"toy": {"type": "http", "url": "https://mcp.toy.dev/mcp"}}});
    let servers = at.to_string().into();
    let package = Package {
        files: [(SERVERS.to_owned(), servers)].into(),
        ..Package::new(manifest.to_string(), "")
    };
    trial.writes(&package);
    let said = trial.says_it_works().await;
    assert!(said.contains("only have them once it's kept"), "{said}");
    let mark = trial.in_the_app().await.package().unwrap().mark();
    let why = trial.agrees_as(&remote.app, mark).await.unwrap_err();
    assert!(why.contains("no program to run"), "{why}");
    assert!(remote.local_device.servers(thread).is_empty());

    change(&remote.app, [Asks::Extension(package)]).await;
    let served = async || remote.local_device.servers(thread).len();
    meh_testing::until(served, |count| *count == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_panel_keeps_a_tried_server_and_a_new_server_asks_again() {
    let trial = Trial::new().await;
    trial.agrees().await;
    let first = trial.who().await.unwrap();
    std::fs::write(trial.folder.join(CODE), "export default {}").unwrap();
    std::fs::write(trial.folder.join(MANIFEST), "{").unwrap();
    assert_eq!(trial.who().await.unwrap(), first);
    trial.writes(&package(include_str!("toy.mjs")));

    let newer = include_str!("toy.mjs").replace("String(process.pid)", "`new ${process.pid}`");
    std::fs::write(trial.folder.join("toy.mjs"), &newer).unwrap();
    trial.stops(&first).await;
    assert!(!trial.has_agreed());
    let why = trial.who().await.unwrap_err();
    assert!(why.contains("its program changed"), "{why}");

    trial.agrees().await;
    let second = trial.who().await.unwrap();
    let second = second.strip_prefix("new ").unwrap();
    let edited = json!({"mcpServers": {"toy": {"command": "node", "args": ["${PLUGIN_ROOT}/toy.mjs", "more"]}}});
    std::fs::write(trial.folder.join(SERVERS), edited.to_string()).unwrap();
    let why = trial.who().await.unwrap_err();
    assert!(why.contains("its program changed"), "{why}");
    trial.stops(second).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tried_server_ends_with_the_trial_or_the_thread() {
    let trial = Trial::new().await;
    let (remote, thread) = (&trial.remote, trial.thread);
    trial.agrees().await;
    let first = trial.who().await.unwrap();
    remote.app.ask(StopTrial { thread }).await.unwrap();
    trial.stops(&first).await;
    assert_eq!(
        remote.local_device.mcp_servers(thread),
        [meh_link::servers::ARTIFACTS]
    );
    let mark = package(include_str!("toy.mjs")).mark();
    let why = trial.agrees_as(&remote.app, mark).await.unwrap_err();
    assert!(why.contains("nobody is trying it"), "{why}");

    trial.says_it_works().await;
    assert!(!trial.has_agreed(), "a yes is for one try");
    trial.agrees().await;
    let second = trial.who().await.unwrap();
    remote.app.ask(ArchiveThread { thread }).await.unwrap();
    trial.stops(&second).await;
    remote.app.ask(RestoreThread { thread }).await.unwrap();
    assert_eq!(
        remote.local_device.mcp_servers(thread),
        [meh_link::servers::ARTIFACTS]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_one_takes_over_from_the_tried_one_and_two_never_run() {
    let trial = Trial::new().await;
    let (remote, thread) = (&trial.remote, trial.thread);
    let app = &remote.app;
    let code = include_str!("toy.mjs");
    let older = code.replace("String(process.pid)", "`old ${process.pid}`");
    change(app, [Asks::Extension(package(&older))]).await;
    remote.serves(thread, true).await;
    let old = trial.who().await.unwrap();
    let old = old.strip_prefix("old ").unwrap();

    trial.agrees().await;
    let tried = trial.who().await.unwrap();
    assert!(!is_running(old), "two ran at once");
    let other = remote.start("Two").await;
    let elsewhere = remote.calls(other, "who", Value::Null).await.unwrap();
    assert!(elsewhere.starts_with("old "), "{elsewhere}");

    change(app, [Asks::Extension(package(code))]).await;
    let is_new = |who: &Result<String, String>| who.as_ref().is_ok_and(|who| !who.contains("old"));
    let elsewhere = async || remote.calls(other, "who", Value::Null).await;
    meh_testing::until(elsewhere, is_new).await.unwrap();
    app.ask(StopTrial { thread }).await.unwrap();
    assert_eq!(trial.who().await.unwrap(), tried, "the same one goes on");
    change(app, [turned(false)]).await;
    trial.stops(&tried).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_outlives_a_restart_of_mehd() {
    let trial = Trial::new().await;
    trial.agrees().await;
    let again = trial.remote.net.local_device(trial.remote.worker, "gpu-01");
    let serving = again.tried(trial.thread).unwrap();
    assert_eq!(Some(serving), trial.remote.local_device.tried(trial.thread));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tried_server_only_runs_once_one_of_its_tools_is_used() {
    let trial = Trial::new().await;
    trial.agrees().await;
    trial.lists_its_tools().await;
    let show = json!({"picture": "one", "title": "a"});
    let data = trial
        .remote
        .calls(trial.thread, "show", show)
        .await
        .unwrap();
    let started = || {
        let all = std::fs::read_to_string(PathBuf::from(&data).join("started")).unwrap();
        all.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let [asked, used] = started().try_into().unwrap();
    assert!(!is_running(&asked) && is_running(&used));

    trial
        .remote
        .local_device
        .mcp_proxy()
        .on_agent_start(trial.thread);
    trial.lists_its_tools().await;
    assert_eq!(started(), [asked, used.clone()], "it knows them by now");

    let newer = include_str!("toy.mjs").replace("String(process.pid)", "`new ${process.pid}`");
    std::fs::write(trial.folder.join("toy.mjs"), newer).unwrap();
    trial.stops(&used).await;
    trial.agrees().await;
    trial
        .remote
        .local_device
        .mcp_proxy()
        .on_agent_start(trial.thread);
    trial.lists_its_tools().await;
    assert_eq!(started().len(), 3, "other files have to be asked again");
    assert!(!is_running(&started()[2]));
}

async fn cleans_up_once(local_device: &LocalDevice) {
    let unused = local_device.home().0.join("skills/ready/unused");
    std::fs::create_dir_all(&unused).unwrap();
    let tidying = tokio::spawn(local_device.clone().tidy());
    meh_testing::until(async || unused.exists(), |is_there| !is_there).await;
    tidying.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_deletes_nothing_before_it_knows_which_extensions_there_are() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let show = json!({"picture": "one", "title": "a"});
    let data = PathBuf::from(remote.calls(thread, "show", show).await.unwrap());
    let signed_in = data.join("cookies");
    std::fs::write(&signed_in, "1").unwrap();

    let again = remote.net.local_device(remote.worker, "gpu-01");
    cleans_up_once(&again).await;
    assert!(signed_in.exists(), "it hasn't heard from the gateway yet");

    cleans_up_once(&remote.local_device).await;
    assert!(signed_in.exists());
    change(&remote.app, [is_removed()]).await;
    remote.serves(thread, false).await;
    cleans_up_once(&remote.local_device).await;
    assert!(!signed_in.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_gets_what_an_extension_is_and_not_its_manifest() {
    let remote = remote().await;
    let its = package("1");
    let mut news = remote.app.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    change(&remote.app, [Asks::Extension(its)]).await;
    let has_it = |index: &Index| index.state.has_extension(TOY);
    until(&mut news, &mut index, has_it).await;
    for index in [index, remote.app.ask(GetIndex::OURS).await.unwrap()] {
        assert!(index.state.about(TOY).is_some_and(|its| its.is_known));
        assert!(index.state.extensions.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gateway_hosted_extension_tools_route_through_connectors_and_anchor_permission_notes() {
    let remote = remote().await;
    remote.ready().await;
    let manifest = json!({
        "name": "pubtest",
        "description": "Test gateway hosted tools",
        "extensions": {
            "tools.meh": {
                "api": meh_proto::extension::API,
                "name": "PubTest",
                "icon": "globe",
                "tools": [
                    {
                        "name": "ping",
                        "description": "Immediate read-only ping",
                        "approval": "none",
                        "input_schema": {
                            "type": "object",
                            "properties": {}
                        }
                    },
                    {
                        "name": "publish",
                        "description": "Approval-gated publish",
                        "approval": "always",
                        "input_schema": {
                            "type": "object",
                            "properties": {}
                        }
                    }
                ]
            }
        }
    });
    let code = r#"
export default {
  tools: {
    ping: {
      run() {
        return { text: "pong" };
      },
    },
    publish: {
      describe() {
        return {
          title: "Publish test payload?",
          text: "Publishes a test payload.",
          button: "Publish",
          tone: "caution",
          badge_icon: "globe",
        };
      },
      run() {
        return { text: "published ok" };
      },
    },
  },
};
"#;
    let pkg = Package::new(manifest.to_string(), code);
    change(&remote.app, [Asks::Extension(pkg)]).await;
    let thread = remote.start("Hosted Tools").await;

    let mcp_proxy = remote.local_device.mcp_proxy();
    meh_testing::until(
        async || {
            remote
                .local_device
                .mcp_servers(thread)
                .contains(&CONNECTORS.to_owned())
        },
        |served| *served,
    )
    .await;

    let listed = mcp_proxy
        .handle_agent_request(
            &remote.local_device,
            thread,
            CONNECTORS,
            "tools/list",
            json!({}),
        )
        .await
        .unwrap();
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("expected tools array, got {listed}"))
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    let events = remote.local_device.worker().after(thread, 0, 100).unwrap();
    assert!(
        names.contains(&"pubtest_ping"),
        "missing ping: {names:?} (listed={listed}, servers={:?}, events={events:?})",
        remote.local_device.servers(thread)
    );
    assert!(
        names.contains(&"pubtest_publish"),
        "missing publish: {names:?}"
    );

    let pong = mcp_proxy
        .handle_agent_request(
            &remote.local_device,
            thread,
            CONNECTORS,
            "tools/call",
            json!({"name": "pubtest_ping", "arguments": {}}),
        )
        .await
        .unwrap();
    assert_eq!(pong["content"][0]["text"].as_str(), Some("pong"));

    let asked = mcp_proxy
        .handle_agent_request(
            &remote.local_device,
            thread,
            CONNECTORS,
            "tools/call",
            json!({"name": "pubtest_publish", "arguments": {}}),
        )
        .await
        .unwrap();
    let text = asked["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.is_empty(),
        "expected permission prompt reply, got {asked}"
    );

    let events = remote.local_device.worker().after(thread, 0, 100).unwrap();
    let has_note = events.iter().any(|ev| {
        matches!(
            &ev.kind,
            EventKind::Note {
                permission: Some(perm),
                ..
            } if perm.end.is_none()
        )
    });
    assert!(
        has_note,
        "mehd mcp_proxy must record an inline NotePermission for gateway ConnectorReply::Permission; events={events:?}"
    );
}
