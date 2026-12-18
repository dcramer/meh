use meh_link::{
    api::{Index, StartThread, ThreadCommand},
    client::{Client, Paired},
    keys::DeviceKey,
    pairing::DeviceKind,
    problem::{Problem, Reason},
    shared::{Change, Op, Setup, Signed, Where},
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ModelChoice, SubthreadEnd, TurnEnd},
    extension::Notes,
    hlc::Clock,
    id::{ProfileId, ProjectId, QuestionId, ThreadId},
    profile::{Account, Harness},
    thread::{Mark, Summary},
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod connectors;

const AGENT_THAT_NEVER_FINISHES: &str = r#"#!/bin/sh
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$HOME/heard"
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"inspect"'*) result='{"account":{"email":"dana@acme.dev","subscriptionType":"max"},"models":[{"value":"default","displayName":"Opus","description":"Most capable"}]}' ;;
    *'"method":"ask"'*) result='"A title"' ;;
    *) result='{}' ;;
  esac
  case "$line" in
    *'"method":"inspect"'*) [ ! -e "$HOME/signed-out" ] || result='{"account":{},"models":[]}' ;;
  esac
  [ -z "$id" ] || printf '{"id":%s,"result":%s}\n' "$id" "$result"
done
"#;
const NO_SERVICE_MANAGER: &str = "#!/bin/sh\nexit 1\n";
const CLAUDE_VERSION: &str = "#!/bin/sh\necho '2.1.0 (Claude Code)'\n";

fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(now.as_millis()).unwrap()
}

fn client_in(folder: &Path) -> Client {
    let app = std::fs::read(folder.join("app.json")).unwrap();
    let app: Value = serde_json::from_slice(&app).unwrap();
    let paired: Paired = serde_json::from_value(app["paired"].clone()).unwrap();
    let key = DeviceKey::load_or_create(&folder.join("device.key")).unwrap();
    Client::new(paired, key).unwrap()
}

fn is_signed_in(index: &Index) -> bool {
    let mut workers = index.workers.values();
    workers.any(|info| !info.profiles.is_empty())
}

#[derive(Debug)]
struct Said {
    code: i32,
    out: String,
    problem: String,
}

impl Said {
    fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|_| panic!("{}{}", self.out, self.problem))
    }

    fn reason(&self) -> Option<Reason> {
        let said: Value = serde_json::from_str(&self.problem).unwrap();
        let problem: Problem = serde_json::from_value(said["error"].clone()).unwrap();
        assert_eq!(problem.exit as i32, self.code, "{}", self.problem);
        problem.reason
    }
}

pub struct Place {
    pub folder: PathBuf,
    port: crate::Port,
    running: Option<Child>,
    person: Option<Client>,
}

impl Place {
    pub fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("meh-cli-{:x}", rand::random::<u32>()));
        let place = Self {
            folder,
            port: crate::Port::reserve(),
            running: None,
            person: None,
        };
        let program = |path: &str, text: &str| {
            let path = place.folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        program("bin/systemctl", NO_SERVICE_MANAGER);
        program("bin/loginctl", NO_SERVICE_MANAGER);
        program("bin/launchctl", NO_SERVICE_MANAGER);
        program("bin/node", AGENT_THAT_NEVER_FINISHES);
        program("agents/claude.mjs", "");
        program(
            "agents/node_modules/@anthropic-ai/claude/claude",
            CLAUDE_VERSION,
        );
        program("home/.claude/.credentials.json", "{}");
        for name in ["meh", "mehd"] {
            let mehd = env!("CARGO_BIN_EXE_mehd");
            symlink(mehd, place.folder.join("bin").join(name)).unwrap();
        }
        place
    }

    async fn with_a_gateway() -> Self {
        Self::new().start_as_a_gateway().await
    }

    pub async fn start_as_a_gateway(mut self) -> Self {
        let home = self.folder.join("home/.meh");
        std::fs::create_dir_all(&home).unwrap();
        let settings = json!({
            "device": "01K0000000000000000000000A",
            "name": "atlas",
            "role": {"role": "gateway", "listen": ["127.0.0.1"], "port": self.port.number},
        });
        std::fs::write(home.join("meh.json"), settings.to_string()).unwrap();
        self.start();
        self.until("meh status", |said| said.out.contains("Listening"))
            .await;
        self
    }

    fn environment(&self) -> BTreeMap<&'static str, String> {
        let at = |path: &str| self.folder.join(path).display().to_string();
        let path = std::env::var("PATH").unwrap_or_default();
        BTreeMap::from([
            ("PATH", format!("{}:{path}", at("bin"))),
            ("HOME", at("home")),
            ("SHELL", "/bin/sh".to_owned()),
            ("XDG_CONFIG_HOME", at("home/.config")),
            ("MEH_HOME", at("home/.meh")),
            ("MEH_AGENTS", at("agents")),
            ("MEH_NODE", at("bin/node")),
        ])
    }

    fn command(&self, line: &str, more: &[(&str, &str)]) -> Command {
        let words = shlex::split(line).unwrap();
        let mut command = Command::new(self.folder.join("bin").join(&words[0]));
        command
            .args(&words[1..])
            .current_dir(&self.folder)
            .env_clear()
            .envs(self.environment())
            .envs(more.iter().copied())
            .stdin(Stdio::null());
        command
    }

    fn start(&mut self) {
        self.start_with(&[]);
    }

    fn start_with(&mut self, more: &[(&str, &str)]) {
        let log = std::fs::File::create(self.folder.join("mehd.log")).unwrap();
        let mut command = self.command("mehd", more);
        self.running = Some(command.stdout(Stdio::null()).stderr(log).spawn().unwrap());
    }

    fn stop(&mut self) {
        if let Some(mut running) = self.running.take() {
            running.kill().unwrap();
            running.wait().unwrap();
        }
    }

    fn run(&self, line: &str) -> Said {
        self.run_with(line, &[])
    }

    fn run_with(&self, line: &str, more: &[(&str, &str)]) -> Said {
        let output = self.command(line, more).output().unwrap();
        Said {
            code: output.status.code().unwrap(),
            out: String::from_utf8(output.stdout).unwrap(),
            problem: String::from_utf8(output.stderr).unwrap(),
        }
    }

    fn done(&self, line: &str) -> Said {
        let said = self.run(line);
        assert_eq!(said.code, 0, "{line}: {}", said.problem);
        said
    }

    #[track_caller]
    fn until(&self, line: &str, is_there: impl Fn(&Said) -> bool) -> impl Future<Output = Said> {
        meh_testing::until(async || self.run(line), is_there)
    }

    fn person(&self) -> &Client {
        self.person.as_ref().expect("nobody has joined yet")
    }

    async fn index(&self) -> Index {
        self.person().get("/v1/index").await.unwrap()
    }

    #[track_caller]
    fn until_index(&self, is_wanted: impl Fn(&Index) -> bool) -> impl Future<Output = Index> {
        let looks = async || self.person().get::<Index>("/v1/index").await;
        let found = meh_testing::until(looks, move |index| index.as_ref().is_ok_and(&is_wanted));
        async { found.await.unwrap() }
    }

    async fn start_a_thread(&self, prompt: &str, title: &str) -> ThreadId {
        let index = self.index().await;
        let start = StartThread {
            id: ThreadId::made_at(now_ms()),
            on: Where::Computer {
                id: *index.workers.keys().next().unwrap(),
            },
            project: *index.state.projects.keys().next().unwrap(),
            profile: *index.state.profiles.keys().next().unwrap(),
            choice: ModelChoice {
                model: "default".into(),
                effort: None,
            },
            content: vec![Block::text(prompt)],
            parent: None,
            sender: None,
            title: Some(title.into()),
            notes: Notes::new(),
        };
        let client = self.person();
        client.post("/v1/threads", &start).await.unwrap()
    }

    #[track_caller]
    fn until_thread(
        &self,
        thread: ThreadId,
        is_wanted: impl Fn(&Summary) -> bool,
    ) -> impl Future<Output = Summary> {
        let its = move |index: &Index| Some(index.threads.get(&thread)?.summary.clone());
        let found = self.until_index(move |index| its(index).is_some_and(|its| is_wanted(&its)));
        async move { its(&found.await).unwrap() }
    }

    #[track_caller]
    fn until_in_a_turn(&self, thread: ThreadId) -> impl Future<Output = Summary> {
        self.until_thread(thread, |its| its.now().is_in_a_turn())
    }

    async fn until_it_asks(&self, thread: ThreadId) -> (QuestionId, Vec<String>, Option<usize>) {
        let asks = self.until_thread(thread, |its| its.question.is_some());
        let wanted = asks.await.question.unwrap();
        let events = self.events(thread).await;
        let asked = events.into_iter().find_map(|event| match event.kind {
            EventKind::Asked {
                id, choices, pick, ..
            } if id == wanted => Some((id, choices, pick)),
            _ => None,
        });
        asked.expect("the question is in the log")
    }

    async fn answer(&self, thread: ThreadId, question: QuestionId, answer: &str) {
        let answer = answer.to_owned();
        let command = ThreadCommand::Answer { question, answer };
        self.tell(thread, command).await;
    }

    async fn archive(&self, thread: ThreadId) {
        let drop_folders = vec![];
        self.tell(thread, ThreadCommand::Archive { drop_folders })
            .await;
    }

    async fn tell(&self, thread: ThreadId, command: ThreadCommand) {
        let path = format!("/v1/threads/{thread}");
        let client = self.person();
        client.post::<Value>(&path, &command).await.unwrap();
    }

    async fn events(&self, thread: ThreadId) -> Vec<Event> {
        let path = format!("/v1/threads/{thread}/log?after=0&limit=200");
        self.person().get(&path).await.unwrap()
    }

    #[track_caller]
    fn until_event(
        &self,
        thread: ThreadId,
        is_it: impl Fn(&EventKind) -> bool,
    ) -> impl Future<Output = Vec<Event>> {
        let is_there = move |events: &Vec<Event>| events.iter().any(|event| is_it(&event.kind));
        meh_testing::until(async move || self.events(thread).await, is_there)
    }

    fn type_in_a_terminal(&self, line: &str, answer: &str) -> String {
        let words = shlex::split(line).unwrap();
        let mut command = CommandBuilder::new(self.folder.join("bin").join(&words[0]));
        command.args(&words[1..]);
        command.cwd(&self.folder);
        command.env_clear();
        for (name, value) in self.environment() {
            command.env(name, value);
        }
        let terminal = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut running = terminal.slave.spawn_command(command).unwrap();
        drop(terminal.slave);
        let mut reader = terminal.master.try_clone_reader().unwrap();
        let mut writer = terminal.master.take_writer().unwrap();
        writer.write_all(answer.as_bytes()).unwrap();
        let mut said = vec![];
        let mut chunk = [0; 1024];
        while let Ok(count @ 1..) = reader.read(&mut chunk) {
            said.extend_from_slice(&chunk[..count]);
        }
        running.wait().unwrap();
        String::from_utf8(said).unwrap()
    }

    fn join_as_script(&self, name: &str) -> (PathBuf, Said) {
        let code = self.done("meh setup code --json").json();
        let link = code["link"].as_str().unwrap().to_owned();
        let folder = self.folder.join(name);
        let line = format!("meh setup join '{link}' --script {name} --json");
        let home = folder.display().to_string();
        let said = self.run_with(&line, &[("MEH_APP_HOME", &home)]);
        (folder, said)
    }

    pub async fn client(&self, name: &str) -> (Client, Index) {
        let (folder, said) = self.join_as_script(name);
        assert_eq!(said.code, 0, "{}", said.problem);
        let client = client_in(&folder);
        let index = client.get("/v1/index").await.unwrap();
        (client, index)
    }

    pub async fn change(&self, client: &Client, ops: impl IntoIterator<Item = Op>) {
        let index: Index = client.get("/v1/index").await.unwrap();
        let mut clock = Clock::resume(client.paired().device, index.newest);
        let sign = |op| {
            let stamp = clock.tick(now_ms());
            Signed::new(&Change { stamp, op }, client.key())
        };
        let signed: Vec<_> = ops.into_iter().map(sign).collect();
        client.post::<Value>("/v1/changes", &signed).await.unwrap();
    }

    async fn with_a_project(self) -> Self {
        self.with_a_project_set_up_by(None).await
    }

    async fn with_a_project_set_up_by(mut self, script: Option<&str>) -> Self {
        let (client, index) = self.client("furnisher").await;
        self.person = Some(client.clone());
        let repo = self.folder.join("home/api");
        std::fs::create_dir_all(&repo).unwrap();
        for line in [
            "git init -q",
            "git -c user.name=T -c user.email=t@example.com commit -q --allow-empty -m one",
        ] {
            let status = Command::new("sh")
                .args(["-c", line])
                .current_dir(&repo)
                .env("HOME", self.folder.join("home"))
                .status();
            assert!(status.unwrap().success());
        }
        let now = now_ms();
        let (project, profile) = (ProjectId::made_at(now), ProfileId::made_at(now));
        let ops = [
            Op::Project {
                id: project,
                name: "api".into(),
            },
            Op::ProjectSetup {
                id: project,
                setup: Setup {
                    script: script.map(str::to_owned),
                    ..Setup::default()
                },
            },
            Op::Profile {
                id: profile,
                harness: Harness::ClaudeCode,
                account: Account::Subscription {
                    email: Some("dana@acme.dev".into()),
                    plan: Some("max".into()),
                },
            },
        ];
        self.change(&client, ops).await;
        let worker = index.workers.keys().next().unwrap();
        let checkout = json!({"do": "checkout", "project": project, "path": repo});
        let path = format!("/v1/workers/{worker}");
        client.post::<Value>(&path, &checkout).await.unwrap();
        client
            .post::<Value>(&path, &json!({"do": "find_accounts"}))
            .await
            .unwrap();
        self.until_index(is_signed_in).await;
        self
    }

    fn use_tool(&self, own: &[(&str, String)], name: &str, arguments: Value) -> String {
        let own: Vec<_> = own.iter().map(|(name, its)| (*name, &**its)).collect();
        let mut command = self.command("mehd mcp", &own);
        let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut server = command.spawn().unwrap();
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        });
        let mut input = server.stdin.take().unwrap();
        writeln!(input, "{call}").unwrap();
        let mut answer = String::new();
        let output = server.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut answer).unwrap();
        drop(input);
        server.wait().unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        let text = answer["result"]["content"][0]["text"].as_str();
        text.unwrap_or_else(|| panic!("{answer}")).to_owned()
    }

    fn key_of_the_last_thread(&self) -> [(&'static str, String); 2] {
        let heard = std::fs::read_to_string(self.folder.join("home/heard")).unwrap();
        let mut starts = heard.lines().filter_map(|line| {
            let asked: Value = serde_json::from_str(line).ok()?;
            let its = &asked["params"]["env"];
            Some([its["MEH_SOCKET"].as_str()?, its["MEH_KEY"].as_str()?].map(str::to_owned))
        });
        let [socket, key] = starts.next_back().unwrap();
        [("MEH_SOCKET", socket), ("MEH_KEY", key)]
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.stop();
        if std::thread::panicking() {
            let home = self.folder.join("home/.meh");
            crate::say_what_happened(&home, &self.folder.join("mehd.log"));
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn meh_alone_never_starts_or_makes_anything() {
    let place = Place::new();
    let said = place.done("meh");
    assert!(said.out.contains("isn't set up yet"), "{}", said.out);
    assert!(said.out.contains("meh setup gateway"), "{}", said.out);
    assert!(!place.folder.join("home/.meh").exists());
    for line in ["meh status", "meh device"] {
        let said = place.run(line);
        assert_eq!((said.code, said.out.as_str()), (8, ""), "{line}");
        assert_eq!(
            said.problem,
            "error: this device isn't set up\n  Try: meh setup gateway, or meh setup join <address>\n"
        );
    }
    assert_eq!(place.done("meh --json").json()["set_up"], false);
    assert!(!place.folder.join("home/.meh").exists());
}

#[tokio::test]
async fn a_throwaway_mehd_has_a_pretend_name_and_only_this_computer_reaches_it() {
    for (more, name) in [
        (vec![("MEH_PRETEND", "atlas")], "atlas"),
        (
            vec![("MEH_PRETEND", "desk"), ("WSL_DISTRO_NAME", "Ubuntu")],
            "Ubuntu on desk",
        ),
    ] {
        let mut place = Place::new();
        place.start_with(&more);
        let file = place.folder.join("home/.meh/meh.json");
        place.until("meh status", |_| file.exists()).await;
        place.stop();
        let mut settings: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(settings["name"], name);

        settings["role"] = json!({"role": "gateway", "listen": [], "port": place.port.number});
        std::fs::write(&file, settings.to_string()).unwrap();
        place.start_with(&more);
        let said = place
            .until("meh status", |said| said.out.contains("Listening"))
            .await;
        let only = format!("Listening on 127.0.0.1:{}.", place.port.number);
        assert!(said.out.lines().any(|line| line == only), "{}", said.out);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_log_is_swapped_when_its_full_and_nothing_is_missed() {
    let mut place = Place::with_a_gateway().await;
    place.stop();
    let log = place.folder.join("home/.meh/mehd.log");
    let older = place.folder.join("home/.meh/mehd.log.1");
    let open = || {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true).open(&log).unwrap()
    };
    let fill = |last: &str| {
        let line = format!("{}\n", "x".repeat(1023));
        open().write_all(line.repeat(10 * 1024).as_bytes()).unwrap();
        writeln!(open(), "{last}").unwrap();
    };
    let is_small = || std::fs::metadata(&log).unwrap().len() < 100_000;

    fill("before it started");
    let mut command = place.command("mehd", &[]);
    let running = command.stdout(Stdio::null()).stderr(open()).spawn();
    place.running = Some(running.unwrap());
    let logs = place
        .until("meh logs -n 30", |said| said.out.contains("ready"))
        .await;
    assert!(logs.out.contains("before it started"), "{}", logs.out);
    assert!(is_small());

    fill("while it ran");
    let mut running = place.running.take().unwrap();
    let mut stop = Command::new("kill");
    assert!(
        stop.arg(running.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    running.wait().unwrap();
    assert!(is_small());
    let new = std::fs::read_to_string(&log).unwrap();
    assert!(new.contains("stopping"), "{new}");
    let before = std::fs::read_to_string(&older).unwrap();
    assert!(before.contains("ready") && before.ends_with("while it ran\n"));
    assert!(!before.contains("before it started"));
    let logs = place.done("meh logs -n 30");
    assert!(logs.out.contains("while it ran") && logs.out.contains("stopping"));
}

#[test]
fn both_programs_say_their_version_and_what_they_are_for() {
    let place = Place::new();
    let version = meh_link::release::VERSION;
    assert_eq!(place.done("meh --version").out, format!("meh {version}\n"));
    assert_eq!(
        place.done("mehd --version").out,
        format!("mehd {version}\n")
    );
    assert!(
        place
            .done("mehd --help")
            .out
            .contains("Everything you type is meh")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_or_out_outside_meh_is_noticed() {
    let place = Place::new();
    let signed_out = place.folder.join("home/signed-out");
    let about_the_account = place.folder.join("home/.claude.json");
    std::fs::write(&signed_out, "").unwrap();
    let mut place = place.start_as_a_gateway().await;
    let (client, _) = place.client("app").await;
    place.person = Some(client.clone());
    let profile = Op::Profile {
        id: ProfileId::made_at(now_ms()),
        harness: Harness::ClaudeCode,
        account: Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("max".into()),
        },
    };
    place.change(&client, [profile]).await;
    let heard = async || {
        let heard = std::fs::read_to_string(place.folder.join("home/heard"));
        heard.unwrap_or_default()
    };
    let has_asked = |heard: &String| heard.contains(r#""method":"inspect""#);
    meh_testing::until(heard, has_asked).await;
    let says = |words: &'static str| move |said: &Said| said.out.contains(words);
    place
        .until("meh doctor", says(", with no sign-in of its own"))
        .await;
    assert!(!is_signed_in(&place.index().await));

    std::fs::remove_file(&signed_out).unwrap();
    let account = json!({"oauthAccount": {"accountUuid": "dana"}});
    std::fs::write(&about_the_account, account.to_string()).unwrap();
    place.until_index(is_signed_in).await;
    place
        .until("meh doctor", says("(Claude Code), signed in\n"))
        .await;

    std::fs::write(&signed_out, "").unwrap();
    std::fs::write(&about_the_account, "{}").unwrap();
    place.until_index(|index| !is_signed_in(index)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_where_nobody_is_signed_in_waits_for_that_and_starts_by_itself() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let signed_out = place.folder.join("home/signed-out");
    let about_the_account = place.folder.join("home/.claude.json");
    std::fs::write(&signed_out, "").unwrap();
    let account = json!({"oauthAccount": {"accountUuid": "nobody"}});
    std::fs::write(&about_the_account, account.to_string()).unwrap();
    place.until_index(|index| !is_signed_in(index)).await;

    let thread = place.start_a_thread("Look around", "Look around").await;
    let asks = |its: &Summary| its.sign_in.is_some();
    let waiting = place.until_thread(thread, asks).await;
    assert_eq!(waiting.mark(), Mark::NeedsYou);
    assert_eq!(waiting.sign_in.unwrap(), "Sign in to Claude on atlas");

    std::fs::remove_file(&signed_out).unwrap();
    std::fs::write(&about_the_account, "{}").unwrap();
    let runs = |its: &Summary| its.now().is_running() && its.sign_in.is_none();
    place.until_thread(thread, runs).await;
    let heard = std::fs::read_to_string(place.folder.join("home/heard")).unwrap();
    assert!(heard.contains("Look around"), "{heard}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_joins_as_a_device_of_its_own() {
    let place = Place::with_a_gateway().await;
    let (folder, said) = place.join_as_script("deploy-bot");
    assert_eq!(said.json()["gateway"], "atlas");
    let mode = |path: PathBuf| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(folder.clone()), 0o700);
    assert_eq!(mode(folder.join("device.key")), 0o600);

    let app = std::fs::read(folder.join("app.json")).unwrap();
    let app: Value = serde_json::from_slice(&app).unwrap();
    let paired: Paired = serde_json::from_value(app["paired"].clone()).unwrap();
    let device = paired.device;
    let key = DeviceKey::load_or_create(&folder.join("device.key")).unwrap();
    let client = Client::new(paired, key).unwrap();
    let index: Index = client.get("/v1/index").await.unwrap();
    assert_eq!(index.state.devices[&device].kind, DeviceKind::Script);
    assert_eq!(index.state.devices[&device].name, "deploy-bot");

    let home = folder.display().to_string();
    let as_script = [("MEH_APP_HOME", home.as_str())];
    let said = place.run_with("meh device --json", &as_script);
    assert_eq!(said.json()[0]["name"], "atlas", "{}", said.problem);
    let tag = Op::DeviceTag {
        id: *index.workers.keys().next().unwrap(),
        tag: "big".into(),
        on: true,
    };
    place.change(&client, [tag]).await;
    let audited = place.done("meh audit").out;
    assert!(
        audited.contains("\tdeploy-bot\ttagged atlas with big"),
        "{audited}"
    );

    let (_, again) = place.join_as_script("deploy-bot");
    assert_eq!(again.code, 3, "{}", again.problem);
    let said = place.run("meh setup join atlas --script other");
    assert_eq!(said.code, 2);
    assert!(
        said.problem.contains("a script needs a code"),
        "{}",
        said.problem
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_again_brings_a_device_back_unless_it_was_removed() {
    let place = Place::with_a_gateway().await;
    let home = place.folder.join("worker");
    let shown = home.display().to_string();
    let on_worker = [("MEH_HOME", shown.as_str())];
    let device = || {
        let settings = std::fs::read(home.join("meh.json")).unwrap();
        let settings: Value = serde_json::from_slice(&settings).unwrap();
        settings["device"].as_str().unwrap().to_owned()
    };
    let join = |more: &str| {
        let code = place.done("meh setup code --json").json();
        let link = code["link"].as_str().unwrap();
        let said = place.run_with(&format!("meh setup join '{link}'{more}"), &on_worker);
        assert_eq!(said.code, 0, "{}", said.problem);
        said.out
    };
    let is_linked = async || {
        let asks = async || place.run_with("meh status", &on_worker);
        meh_testing::until(asks, |said| said.code == 0).await;
    };
    let pid = || std::fs::read_to_string(home.join("run/mehd.pid")).unwrap();

    join("");
    is_linked().await;
    let (first, running) = (device(), pid());
    let said = join("");
    assert!(said.contains("still belongs to atlas"), "{said}");
    assert_eq!(pid(), running, "one that's connected isn't interrupted");

    for more in ["", " --leave"] {
        assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
        join(more);
        is_linked().await;
        assert_eq!(device(), first, "it's still the same device");
    }

    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
    let file = home.join("meh.json");
    let settings = std::fs::read_to_string(&file).unwrap();
    let here = format!("127.0.0.1:{}", place.port.number);
    assert!(settings.contains(&here), "{settings}");
    let nowhere = crate::Port::reserve();
    let elsewhere = format!("127.0.0.1:{}", nowhere.number);
    std::fs::write(&file, settings.replace(&here, &elsewhere)).unwrap();
    join("");
    is_linked().await;
    assert_eq!(device(), first, "it only has a new address");
    let settings = std::fs::read_to_string(&file).unwrap();
    assert!(settings.contains(&here), "it remembers: {settings}");

    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
    let name = place.run_with("meh setup join", &on_worker);
    assert_ne!(name.code, 0, "it still has to know where");
    let settings = std::fs::read_to_string(home.join("meh.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let name = settings["name"].as_str().unwrap();
    place.done(&format!("meh device remove '{name}' --yes"));
    join(" --leave");
    is_linked().await;
    assert_ne!(device(), first, "a removed one is let in as a new one");
    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_worker_only_its_gateway_or_a_client_looks_after_your_devices() {
    let place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str())];
    let run = |line: &str| place.run_with(line, &on_worker);
    let link = || {
        let code = place.done("meh setup code --json").json();
        code["link"].as_str().unwrap().to_owned()
    };
    let joined = run(&format!("meh setup join '{}'", link()));
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let asks = async || run("meh status");
    meh_testing::until(asks, |said| said.code == 0).await;

    for line in ["meh device", "meh audit", "meh update --all"] {
        let refused = run(line);
        assert_eq!(refused.code, 3, "{line}: {}", refused.out);
        assert_eq!(
            refused.problem,
            "error: this device only runs threads, so it can't look after your devices\n  \
             Try: the same command on atlas, your gateway\n"
        );
    }
    let said = run("meh");
    assert_eq!(said.code, 0, "{}", said.problem);
    assert!(said.out.contains("connected to atlas"), "{}", said.out);
    assert!(run("meh --json").json()["others"].is_null());
    let update = run("meh update --check");
    assert_eq!(update.code, 0, "{}", update.problem);

    let said = run(&format!("meh setup join '{}' --script here", link()));
    assert_eq!(said.code, 0, "{}", said.problem);
    assert!(said.out.contains("meh uses it here"), "{}", said.out);
    assert_eq!(run("meh --json").json()["others"], json!([]));
    let all = run("meh device --json").json();
    let this = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|it| it["this"] == true);
    assert_eq!(this.count(), 1, "it knows which device it's on: {all}");
    assert_eq!(run("meh stop").code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_script_is_refused_until_its_resumed() {
    let place = Place::with_a_gateway().await;
    let (robot, joined) = place.join_as_script("robot");
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let robot = robot.display().to_string();
    let as_robot = [("MEH_APP_HOME", robot.as_str())];
    let asks = || place.run_with("meh device", &as_robot);
    assert_eq!(asks().code, 0);

    let early = place.done("meh device resume robot").out;
    assert!(early.contains("robot isn't suspended"), "{early}");
    for _ in 0..2 {
        let said = place.done("meh device suspend robot").out;
        assert!(said.contains("robot is suspended"), "{said}");
    }
    let refused = asks();
    assert_eq!(refused.code, 3, "{}", refused.problem);
    assert!(refused.problem.contains("suspended"), "{}", refused.problem);
    let gateway = place.run("meh device suspend atlas");
    assert_eq!(gateway.code, 3, "{}", gateway.problem);
    place.done("meh device resume robot");
    assert_eq!(asks().code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn at_the_gateway_you_can_cut_off_a_client_thats_called_the_same() {
    let place = Place::with_a_gateway().await;
    let (robot, joined) = place.join_as_script("atlas");
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let robot = robot.display().to_string();
    let as_robot = [("MEH_APP_HOME", robot.as_str())];
    let asks = || place.run_with("meh device", &as_robot).code;
    assert_eq!(asks(), 0);
    place.done("meh device suspend atlas");
    assert_eq!(asks(), 3);
    place.done("meh device resume atlas");
    assert_eq!(asks(), 0);
    let said = place.done("meh device remove atlas --yes").out;
    assert!(said.contains("meh setup code"), "{said}");
    assert_eq!(asks(), 3);
    let gateway = place.run("meh device remove atlas --yes");
    assert!(gateway.problem.contains("your gateway"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_can_be_let_in_without_interrupting_a_gateway() {
    let place = Place::with_a_gateway().await;
    let running = || std::fs::read_to_string(place.folder.join("home/.meh/run/mehd.pid")).unwrap();
    let before = running();
    let said = place.done("meh setup gateway --code K7Q4M2");
    assert!(said.out.contains("#K7Q4M2"), "{}", said.out);
    assert_eq!(running(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_couldnt_join_another_one_is_still_itself() {
    let mut place = Place::with_a_gateway().await;
    let identity = || {
        let home = place.folder.join("home/.meh");
        let settings = std::fs::read(home.join("meh.json")).unwrap();
        let settings: Value = serde_json::from_slice(&settings).unwrap();
        let key = std::fs::read(home.join("device.key")).unwrap();
        (settings["device"].clone(), key)
    };
    let before = identity();
    place.done("meh setup reset --yes");
    let nowhere = crate::Port::reserve();
    let line = format!("meh setup join 127.0.0.1:{} --code K7Q4M2", nowhere.number);
    assert_eq!(place.run(&line).code, 4);
    assert_eq!(identity(), before);
    let said = place.done("meh setup gateway --listen 127.0.0.1");
    assert!(said.out.contains("is a gateway now"), "{}", said.out);
    place.done("meh stop");
    place.running = None;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_gateway_takes_another_port_if_its_own_is_gone_by_then() {
    let mut place = Place::with_a_gateway().await;
    place.done("meh stop");
    place.running = None;
    let _another_program = std::net::TcpListener::bind(("127.0.0.1", place.port.number)).unwrap();
    let said = place.done("meh setup gateway --code K7Q4M2");
    let taken = format!("127.0.0.1:{}", place.port.number);
    assert!(said.out.contains("#K7Q4M2"), "{}", said.out);
    assert!(!said.out.contains(&taken), "{}", said.out);
    place.done("meh stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_others_know_keeps_its_port() {
    let mut place = Place::with_a_gateway().await;
    assert_eq!(place.join_as_script("robot").1.code, 0);
    place.done("meh stop");
    place.running = None;
    let another_program = std::net::TcpListener::bind(("127.0.0.1", place.port.number)).unwrap();
    let said = place.run("meh setup gateway --code K7Q4M2 --json");
    assert_eq!(said.code, 4);
    let Some(Reason::DidntStart { why: Some(why) }) = said.reason() else {
        panic!("{}", said.problem);
    };
    let taken = format!("another program already uses port {}", place.port.number);
    assert_eq!(why, taken);

    drop(another_program);
    place.done("meh start");
    assert!(!place.folder.join("home/.meh/run/failure").exists());
    place.done("meh stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_which_gateway_it_has_and_if_that_answers() {
    let mut place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str())];
    let link = place.done("meh setup code --json").json()["link"].clone();
    let join = format!("meh setup join '{}' --json", link.as_str().unwrap());
    let joined = place.run_with(&join, &on_worker);
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let name = joined.json()["name"].as_str().unwrap().to_owned();

    let has = |answers| {
        let gateway = "atlas".to_owned();
        Some(Reason::HasAnotherGateway { gateway, answers })
    };
    let become_one = "meh setup gateway --code K7Q4M2 --json";
    let refused = place.run_with(become_one, &on_worker);
    assert_eq!((refused.code, refused.reason()), (1, has(true)));

    let looks = format!("meh doctor '{name}' --json");
    let has_a_report = |said: &Said| !said.out.is_empty();
    let looked = place.until(&looks, has_a_report).await;
    let report = looked.json()["report"].as_str().unwrap().to_owned();
    let is_bad = report.lines().any(|line| line.starts_with("BAD "));
    assert_eq!(looked.code, i32::from(is_bad), "{report}");

    place.stop();
    let refused = place.run_with(become_one, &on_worker);
    assert_eq!((refused.code, refused.reason()), (1, has(false)));
    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
}

#[test]
fn mehd_takes_only_flags() {
    let place = Place::new();
    for line in ["mehd code", "mehd reset", "mehd device list"] {
        let said = place.run(line);
        assert_eq!(
            (said.code, said.problem.as_str()),
            (
                2,
                "meh: mehd takes no commands. Everything you type is meh\n  Try: meh --help\n"
            ),
            "{line}"
        );
    }
    let said = place.run("mehd --join");
    assert_eq!(said.code, 2);
    assert!(said.problem.contains("--join"), "{}", said.problem);
    assert!(!place.folder.join("home/.meh").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_exit_code_means_one_thing() {
    let mut place = Place::with_a_gateway().await;
    let refused = place.run("meh device remove atlas --yes");
    let failed = place.run("meh doctor nobody");
    let wrong = place.run("meh device remove");
    place.stop();
    let away = place.run("meh device");
    let as_json = place.run("meh device --json");
    let nobody = place.run_with("meh device", &[("MEH_APP_HOME", "/nowhere")]);

    assert!(
        nobody.problem.contains("nothing has joined"),
        "{}",
        nobody.problem
    );
    assert_eq!(failed.code, 1, "{}", failed.problem);
    assert_eq!(wrong.code, 2, "{}", wrong.problem);
    assert_eq!(refused.code, 3, "{}", refused.problem);
    assert_eq!(away.code, 4, "{}", away.problem);
    for said in [&failed, &refused, &away] {
        assert!(said.problem.starts_with("error: "), "{}", said.problem);
        assert!(said.problem.contains("\n  Try: "), "{}", said.problem);
    }
    let problem: Value = serde_json::from_str(&as_json.problem).unwrap();
    assert_eq!(problem["error"]["exit"], "unreachable");
    assert_eq!((as_json.code, as_json.out.as_str()), (4, ""));
}

#[tokio::test(flavor = "multi_thread")]
async fn meh_alone_says_what_it_knows_although_something_is_off() {
    let mut place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str()), ("MEH_PRETEND", "gpu-01")];
    let link = place.done("meh setup code --json").json()["link"].clone();
    let join = format!("meh setup join '{}' --json", link.as_str().unwrap());
    let joined = place.run_with(&join, &on_worker);
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let on_the_worker = async || place.run_with("meh", &on_worker);
    let said = meh_testing::until(on_the_worker, |said| said.code == 0).await;
    assert!(said.out.contains("gpu-01, connected to atlas."), "{said:?}");
    let all_is_well = place.done("meh");
    assert!(!all_is_well.out.contains("gpu-01"), "{all_is_well:?}");

    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
    let stopped = place.run_with("meh", &on_worker);
    assert_eq!(stopped.code, 4);
    assert!(
        stopped.out.contains(" on gpu-01, which belongs to atlas."),
        "{stopped:?}"
    );
    assert_eq!(
        stopped.problem,
        "error: mehd isn't running on this device\n  Until it runs, threads here stand still.\n  \
         Try: meh start, or meh doctor to find out why\n"
    );
    let is_away = |said: &Said| said.out.contains("\ngpu-01 has been offline since ");
    for line in ["meh", "meh status"] {
        let said = place.until(line, is_away).await;
        assert!(said.out.ends_with("  meh doctor gpu-01\n"), "{said:?}");
        assert_eq!(said.code, 0, "it's fine itself: {said:?}");
    }
    let others = place.done("meh --json").json()["others"].clone();
    assert_eq!(others[0]["name"], "gpu-01", "{others}");
    let suspended = place.done("meh device suspend gpu-01 --json").json();
    assert_eq!(suspended["suspended"], true);
    assert_eq!(place.done("meh --json").json()["others"], json!([]));
    place.done("meh device resume gpu-01");

    place.stop();
    assert_eq!(place.run_with("meh start", &on_worker).code, 0);
    let alone = place.run_with("meh", &on_worker);
    assert_eq!(alone.code, 4);
    assert!(
        alone.out.contains("gpu-01, not connected to atlas."),
        "{alone:?}"
    );
    assert!(alone.problem.contains("Check that it's on"), "{alone:?}");
    let gateway = place.run("meh --json");
    assert_eq!(gateway.code, 4);
    assert_eq!(gateway.json()["name"], "atlas");
    assert!(gateway.json()["release"].is_null());
    let why = &gateway.problem;
    assert!(why.contains("your apps and other devices can't"), "{why}");
    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_reach_meh_through_mcp() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();

    assert_eq!(place.use_tool(&own, "thread_list", json!({})), "None.");
    let started = place.use_tool(
        &own,
        "thread_start",
        json!({"prompt": "Write a test", "title": "Test"}),
    );
    assert_eq!(
        started,
        "Started \"Test\" as test. Use wait to hear when it's finished."
    );
    let children = place.use_tool(&own, "thread_list", json!({}));
    assert!(children.starts_with("test \"Test\": "), "{children}");
    let waiting = json!({"for": "threads", "threads": ["test"], "minutes": 60});
    place.use_tool(&own, "wait", waiting);
    let elsewhere = place.use_tool(&own, "thread_read", json!({"thread": "nobody"}));
    assert_eq!(
        elsewhere,
        "no thread in this project is called nobody\n  Try: thread_list, with the scope project"
    );

    let question = json!({"question": "Keep the old API?", "choices": ["Yes", "No"], "pick": 2});
    place.use_tool(&own, "ask_user", question);
    let (question, choices, pick) = place.until_it_asks(race).await;
    assert_eq!((choices, pick), (vec!["Yes".into(), "No".into()], Some(1)));
    place.answer(race, question, "No").await;
    let answered = place.index().await.threads[&race].summary.mark();
    assert_ne!(answered, Mark::NeedsYou);

    let threads = place.index().await.threads;
    let mut below = threads
        .iter()
        .filter(|(_, its)| its.summary.title == "Test");
    let (&test, _) = below.next().unwrap();
    place.archive(test).await;
    let was_stopped = |kind: &EventKind| {
        let EventKind::SubthreadFinished { end, .. } = kind else {
            return false;
        };
        *end == SubthreadEnd::Stopped
    };
    place.until_event(race, was_stopped).await;

    let message = json!({"thread": "test", "message": "Test the refresh too"});
    place.use_tool(&own, "thread_send", message);
    let was_told = |kind: &EventKind| {
        let EventKind::ThreadTold { title, message, .. } = kind else {
            return false;
        };
        title == "Test" && message == "Test the refresh too"
    };
    place.until_event(race, was_told).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_gets_its_own_thread_when_the_person_says_so() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();

    let step = |status: &str| json!([{"content": "Fix the footer", "status": status}]);
    let plan = json!({"items": step("in_progress"), "scope": "new_task"});
    let refused = place.use_tool(&own, "update_plan", plan);
    assert!(refused.contains("thread_offer"), "{refused}");
    let plan = json!({"items": step("in_progress"), "scope": "first_task"});
    let planned = place.use_tool(&own, "update_plan", plan);
    assert_eq!(planned, "Step 1 of 1 is in progress.");
    let done = place.use_tool(&own, "update_plan", json!({"done": [1]}));
    assert_eq!(done, "Every step is done.");

    let task = json!({"title": "Fix the footer", "prompt": "Fix the footer on phones"});
    let asked = place.use_tool(&own, "thread_offer", task);
    assert!(asked.starts_with("Asked."), "{asked}");
    let (question, choices, _) = place.until_it_asks(race).await;
    assert_eq!(choices[0], "New thread");
    place.answer(race, question, "New thread").await;
    until_heard(&place, "Fix the footer on phones", 1).await;
    let threads = place.index().await.threads;
    let mut its = threads.values().map(|its| &its.summary);
    let footer = its.find(|its| its.title == "Fix the footer").unwrap();
    assert!(footer.parent.is_none(), "{footer:?}");
    let is_split_off = |kind: &EventKind| {
        let EventKind::ThreadSplitOff { title, .. } = kind else {
            return false;
        };
        title == "Fix the footer"
    };
    place.until_event(race, is_split_off).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_suggests_a_few_things_and_may_take_them_back() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let race = place.start_a_thread("Fix the race", "Race").await;
    place.until_in_a_turn(race).await;
    let own = place.key_of_the_last_thread();
    let suggest = |title: &str| {
        let what = json!({"title": title, "why": "It's broken.", "prompt": "Fix it"});
        place.use_tool(&own, "thread_suggest", what)
    };
    for title in ["One", "Two", "Three"] {
        assert!(suggest(title).starts_with("Suggested."));
    }
    assert!(suggest("one").starts_with("You suggested that already"));
    assert!(suggest("Four").starts_with("3 suggestions in a turn"));
    let take_back = || place.use_tool(&own, "thread_unsuggest", json!({"title": "Two"}));
    assert_eq!(take_back(), "Taken back.");
    assert!(take_back().starts_with("no suggestion called \"Two\" is open"));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_person_at_a_terminal_is_asked() {
    let place = Place::with_a_gateway().await;
    let (robot, joined) = place.join_as_script("robot");
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let robot = robot.display().to_string();
    let as_robot = [("MEH_APP_HOME", robot.as_str())];
    let is_let_in = || place.run_with("meh device", &as_robot).code == 0;

    let said = place.run("meh device remove robot");
    assert_eq!(said.code, 2);
    assert!(said.problem.contains("--yes"), "{}", said.problem);
    let said = place.type_in_a_terminal("meh device remove robot", "n\n");
    assert!(
        said.contains("Remove robot? It's cut off right away. Continue? [y/N]"),
        "{said}"
    );
    assert!(said.contains("Nothing changed."), "{said}");
    assert!(is_let_in());
    let said = place.type_in_a_terminal("meh device", "");
    assert!(said.contains("atlas  online  0 running"), "{said}");
    let said = place.done("meh device").out;
    assert!(said.contains("atlas\tonline\t0 running"), "{said}");
    let said = place.type_in_a_terminal("meh device remove robot", "y\n");
    assert!(said.contains("Removed robot."), "{said}");
    assert!(!is_let_in());
}

fn found_by_the_last_agent(place: &Place, program: &str) -> bool {
    let heard = std::fs::read_to_string(place.folder.join("home/heard")).unwrap();
    let mut starts = heard.lines().filter_map(|line| {
        let asked: Value = serde_json::from_str(line).ok()?;
        let path = asked["params"]["env"]["PATH"].as_str()?;
        (asked["method"] == "start").then(|| path.to_owned())
    });
    let path = starts.next_back().unwrap();
    std::env::split_paths(&path).any(|folder| folder.join(program).is_file())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_added_to_path_while_mehd_runs_is_found_by_the_next_agent() {
    for (shell, file) in [
        ("/bin/zsh", ".zshrc"),
        ("/bin/bash", ".bashrc"),
        ("/usr/bin/fish", ".config/fish/config.fish"),
    ] {
        if !std::path::Path::new(shell).exists() {
            continue;
        }
        let mut place = Place::with_a_gateway().await.with_a_project().await;
        place.stop();
        let bare = [("SHELL", shell), ("PATH", "/usr/bin:/bin")];
        let file = place.folder.join("home").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        place.start_with(&bare);
        let is_up = |said: &Said| said.out.contains("Listening");
        place.until("meh status", is_up).await;

        place.start_a_thread("Look before", "Before").await;
        until_heard(&place, "Look before", 1).await;
        assert!(!found_by_the_last_agent(&place, "just-installed"));

        let folder = place.folder.join("new/bin");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("just-installed"), "").unwrap();
        let line = format!("export TOKEN=hush PATH=\"{}:$PATH\"\n", folder.display());
        std::fs::write(&file, line).unwrap();
        place.start_a_thread("Look after", "After").await;
        until_heard(&place, "Look after", 1).await;
        assert!(found_by_the_last_agent(&place, "just-installed"), "{shell}");

        let name = shell.rsplit('/').next().unwrap();
        let said = place.run("meh doctor").out;
        let fine = format!("✓ agents get the PATH of a new {name}");
        assert!(said.contains(&fine), "{said}");
        for written in ["home/heard", "mehd.log"] {
            let text = std::fs::read_to_string(place.folder.join(written)).unwrap();
            assert!(!text.contains("hush"), "{written}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_cant_answer_is_a_problem_until_it_can() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    place.stop();
    let profile = place.folder.join("home/.profile");
    std::fs::write(&profile, "exit\n").unwrap();
    place.start_with(&[("PATH", "/usr/bin:/bin")]);
    let why = "sh ended before it said its PATH. Agents may miss programs";
    let shows = |said: &Said| said.out.contains(why);
    let said = place.until("meh device --json", shows).await;
    assert_eq!(said.json()[0]["problems"], json!([why]));
    let said = place.run("meh doctor").out;
    let only = format!("✗ {why}. They only get /usr/bin:/bin\n");
    assert!(said.contains(&only), "{said}");

    std::fs::write(&profile, "").unwrap();
    place.start_a_thread("Look again", "Again").await;
    let is_fine = |said: &Said| said.json()[0]["problems"] == json!([]);
    place.until("meh device --json", is_fine).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn git_finds_what_a_new_worktree_needs() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    place.stop();
    let home = place.folder.join("home");
    let settings = "[filter \"big\"]\n\tclean = cat\n\tsmudge = my-lfs\n\trequired = true\n";
    std::fs::write(home.join(".gitconfig"), settings).unwrap();
    let commit = "echo '*.big filter=big' > .gitattributes && echo big > a.big && git add . && \
                  git -c user.name=T -c user.email=t@example.com commit -q -m two";
    let committed = Command::new("sh")
        .args(["-c", commit])
        .current_dir(home.join("api"))
        .env("HOME", &home)
        .status();
    assert!(committed.unwrap().success());
    place.start_with(&[("PATH", "/usr/bin:/bin")]);
    let is_up = |said: &Said| said.out.contains("Listening");
    place.until("meh status", is_up).await;

    let folder = place.folder.join("new/bin");
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("my-lfs");
    std::fs::write(&program, "#!/bin/sh\ncat\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let line = format!("PATH=\"{}:$PATH\"\n", folder.display());
    std::fs::write(home.join(".profile"), line).unwrap();
    let look = place.start_a_thread("Look at it", "Look").await;
    place.until_in_a_turn(look).await;
    let made = home.join(".meh/worktrees/api/look/a.big");
    assert_eq!(std::fs::read_to_string(made).unwrap(), "big\n");
}

#[cfg(target_os = "linux")]
async fn until_gone(pid: &str) {
    let process = std::path::Path::new("/proc").join(pid.trim());
    let is_there = async || process.exists();
    meh_testing::until(is_there, |is_there| !is_there).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_program_that_hides_from_others_is_stopped_with_its_shell() {
    let place = Place::new();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let has_an_agent = std::env::split_paths(&path).any(|it| it.join("ssh-agent").is_file());
    let hides = if has_an_agent {
        "eval \"$(ssh-agent -s)\"\necho $SSH_AGENT_PID > ~/left\n"
    } else {
        "setsid -f env -i sh -c 'echo $$ > left; exec sleep 600'\nsleep 1\n"
    };
    std::fs::write(place.folder.join("home/.profile"), hides).unwrap();
    assert_eq!(place.done("mehd path").json()["problem"], Value::Null);
    let left = std::fs::read_to_string(place.folder.join("home/left")).unwrap();
    until_gone(&left).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_shell_is_stopped_although_nobody_waits_for_its_answer_anymore() {
    let place = Place::new();
    let hangs = "echo $$ > ~/left\nsleep 600\n";
    std::fs::write(place.folder.join("home/.profile"), hangs).unwrap();
    let mut asking = place.command("mehd path", &[]);
    let mut asking = asking.stdout(Stdio::piped()).spawn().unwrap();
    drop(asking.stdout.take());
    asking.wait().unwrap();
    let left = std::fs::read_to_string(place.folder.join("home/left")).unwrap();
    until_gone(&left).await;
}

#[cfg(target_os = "linux")]
#[test]
fn a_service_from_before_forgets_the_path_its_file_has() {
    let place = Place::new();
    let systemctl = place.folder.join("bin/systemctl");
    let says = "#!/bin/sh\necho 'PATH=/from-systemd:/usr/bin:/bin'\n";
    std::fs::write(systemctl, says).unwrap();
    let old = format!("{}/bin:/stale:/usr/bin:/bin", place.folder.display());
    let path = || {
        let said = place.run_with("mehd path", &[("PATH", &old)]);
        said.json()["path"].as_str().unwrap().to_owned()
    };
    assert!(
        path().contains("/stale"),
        "one started by hand keeps its own"
    );
    let file = place.folder.join("home/.config/systemd/user/mehd.service");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let unit = format!("[Service]\nEnvironment=\"PATH={old}\"\nRestart=always\n");
    std::fs::write(file, unit).unwrap();
    let now = path();
    assert!(!now.contains("/stale"), "{now}");
    assert!(now.contains("/from-systemd"), "{now}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_service_in_wsl_has_the_windows_folders_of_a_new_session() {
    let place = Place::new();
    let program = |name: &str, does: &str| {
        let text = format!("#!/bin/sh\n{does}\n");
        std::fs::write(place.folder.join("bin").join(name), text).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(place.folder.join("bin").join(name), mode).unwrap();
    };
    let bin = place.folder.join("bin").display().to_string();
    let services = format!("{bin}:/only/systemd:/usr/bin:/bin");
    let session = format!("{bin}:/usr/bin:/bin:/drives/c/Windows/System32:/drives/c/VS Code/bin");
    let asked = r#"[ "$1 $2" = '-u C:\Windows\System32\wsl.exe' ] || exit 1"#;
    let path_of = |own: &str| {
        let wsl = [
            ("PATH", own),
            ("MEH_PRETEND", "desk"),
            ("WSL_DISTRO_NAME", "Ubuntu 24"),
        ];
        let started = std::time::Instant::now();
        let answer = place.run_with("mehd path", &wsl).json();
        assert_eq!(answer["problem"], Value::Null);
        assert!(started.elapsed() < Duration::from_secs(8));
        answer["path"].as_str().unwrap().to_owned()
    };
    program("systemctl", &format!("echo 'PATH={services}'"));
    program("wslpath", &format!("{asked}\necho '{bin}/wsl.exe'"));
    let wants = "[ \"$*\" = '-d Ubuntu 24 -e printenv PATH' ] || exit 1";
    program("wsl.exe", &format!("{wants}\necho '{session}'"));
    let path = path_of(&services);
    assert!(path.contains(":/drives/c/VS Code/bin"), "{path}");
    assert!(path.contains(":/only/systemd"), "{path}");

    let own = format!("{bin}:/mine:/usr/bin:/bin");
    let kept = path_of(&own);
    assert!(
        kept.contains("/mine") && !kept.contains("/drives"),
        "{kept}"
    );

    let without_them = "PATH=$(printf %s \"$PATH\" | sed 's/:.drives.*//')\n";
    let profile = place.folder.join("home/.profile");
    std::fs::write(&profile, without_them).unwrap();
    assert!(
        !path_of(&services).contains("/drives"),
        "a terminal wouldn't"
    );
    std::fs::remove_file(&profile).unwrap();

    for cant in [
        "exit 1",
        "echo 'There is no distribution'",
        "echo '/ is not a path'",
        "printf '/\\0u\\0s\\0r\\0'",
        "sleep 600",
    ] {
        program("wsl.exe", cant);
        let path = path_of(&services);
        assert!(
            path.contains("/usr/bin") && !path.contains("/drives"),
            "{path}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_thread_asks_the_shell_once() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let profile = place.folder.join("home/.profile");
    std::fs::write(profile, "echo >> ~/asked\n").unwrap();
    place.start_a_thread("Look once", "Once").await;
    until_heard(&place, "Look once", 1).await;
    let asked = std::fs::read_to_string(place.folder.join("home/asked")).unwrap();
    assert_eq!(asked.lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_setup_script_installs_is_found_by_the_agent_after_it() {
    let installs = "mkdir ~/new && touch ~/new/just-installed";
    let place = Place::with_a_gateway().await;
    let place = place.with_a_project_set_up_by(Some(installs)).await;
    let profile = place.folder.join("home/.profile");
    std::fs::write(profile, "[ ! -d ~/new ] || PATH=~/new:$PATH\n").unwrap();
    place.start_a_thread("Look at once", "Look").await;
    until_heard(&place, "Look at once", 1).await;
    assert!(found_by_the_last_agent(&place, "just-installed"));
}

fn times_heard(place: &Place, text: &str) -> usize {
    let heard = std::fs::read_to_string(place.folder.join("home/heard")).unwrap_or_default();
    let sends = heard.lines().filter(|line| {
        let asked: Value = serde_json::from_str(line).unwrap_or_default();
        asked["method"] == "send" && asked["params"].to_string().contains(text)
    });
    sends.count()
}

async fn until_heard(place: &Place, text: &str, times: usize) {
    let heard = async || times_heard(place, text);
    meh_testing::until(heard, |heard| *heard >= times).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_carries_on_after_mehd_was_killed_and_what_it_left_is_gone() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    let login = place.start_a_thread("Fix the login", "Login").await;
    until_heard(&place, "Fix the login", 1).await;

    let second = place.run("mehd");
    assert_eq!(second.code, 1);
    assert!(second.problem.contains("meh is already running here"));
    let state = place.index().await.threads[&login].summary.now();
    assert!(state.is_running(), "the second one did harm: {state:?}");

    let mut left = Command::new("sleep")
        .arg("600")
        .env("MEH_THREAD", login.to_string())
        .spawn()
        .unwrap();
    place.stop();
    place.start();
    until_heard(&place, "Fix the login", 2).await;
    let status = left.try_wait().unwrap();
    let _ = left.kill();
    assert!(status.is_some(), "what the last mehd left still runs");
    place.until_in_a_turn(login).await;
    let has_failed = |event: &Event| {
        let EventKind::TurnFinished { end, .. } = &event.kind else {
            return false;
        };
        matches!(end, TurnEnd::Failed { .. })
    };
    let events = place.events(login).await;
    assert!(!events.iter().any(has_failed), "{events:?}");
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_mehd_you_built_takes_the_next_one_from_a_file() {
    let mut place = Place::with_a_gateway().await;
    place.stop();
    let mehd = place.folder.join("bin/mehd");
    let built = place.folder.join("built");
    std::fs::remove_file(&mehd).unwrap();
    let stripped = Command::new("strip")
        .arg("-o")
        .args([&mehd, &PathBuf::from(env!("CARGO_BIN_EXE_mehd"))])
        .status();
    assert!(stripped.unwrap().success());
    let mut newer = std::fs::read(&mehd).unwrap();
    newer.extend_from_slice(b"newer");
    std::fs::write(&built, &newer).unwrap();
    std::fs::set_permissions(&built, std::fs::Permissions::from_mode(0o755)).unwrap();
    place.start();
    let is_up = |said: &Said| said.out.contains("Listening");
    place.until("meh status", is_up).await;

    let none = place.run("meh update --from bin/node");
    assert_eq!(none.code, 1);
    assert!(none.problem.contains("can't be used"), "{}", none.problem);

    let sent = |said: &Said| said.code == 0 && said.json()["sent"] == true;
    place.until("meh update --from built --json", sent).await;
    let runs_it = |said: &Said| said.out.ends_with(" already.\n");
    place.until("meh update --from built", runs_it).await;
    assert_eq!(std::fs::read(&mehd).unwrap(), newer);
}
