use meh_link::{
    api::{Index, StartThread, ThreadCommand, devices::GetIndex},
    client::{Client, Paired},
    keys::DeviceKey,
    problem::{Problem, Reason},
    shared::{Setup, Where},
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ModelChoice},
    extension::Notes,
    id::{ProfileId, ProjectId, QuestionId, ThreadId},
    profile::{Account, Harness},
    thread::Summary,
};
use mehd::gateway::changes::{Op, Signed};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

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

pub fn now_ms() -> u64 {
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

pub fn is_signed_in(index: &Index) -> bool {
    let mut workers = index.workers.values();
    workers.any(|info| !info.agents.profiles.is_empty())
}

#[derive(Debug)]
pub struct Said {
    pub code: i32,
    pub out: String,
    pub problem: String,
}

impl Said {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|_| panic!("{}{}", self.out, self.problem))
    }

    pub fn reason(&self) -> Option<Reason> {
        let said: Value = serde_json::from_str(&self.problem).unwrap();
        let problem: Problem = serde_json::from_value(said["error"].clone()).unwrap();
        assert_eq!(problem.exit as i32, self.code, "{}", self.problem);
        problem.reason
    }
}

pub struct Place {
    pub folder: meh_testing::Folder,
    pub port: crate::Port,
    pub running: Option<Child>,
    pub person: Option<Client>,
}

impl Place {
    pub fn new() -> Self {
        let folder = meh_testing::Folder::new();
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
        program("home/.claude.json", "{}");
        for name in ["meh", "mehd"] {
            let mehd = env!("CARGO_BIN_EXE_mehd");
            symlink(mehd, place.folder.join("bin").join(name)).unwrap();
        }
        place
    }

    pub async fn with_a_gateway() -> Self {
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

    pub fn command(&self, line: &str, more: &[(&str, &str)]) -> Command {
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

    pub fn start(&mut self) {
        self.start_with(&[]);
    }

    pub fn start_with(&mut self, more: &[(&str, &str)]) {
        let log = std::fs::File::create(self.folder.join("mehd.log")).unwrap();
        let mut command = self.command("mehd", more);
        self.running = Some(command.stdout(Stdio::null()).stderr(log).spawn().unwrap());
    }

    pub fn stop(&mut self) {
        if let Some(mut running) = self.running.take() {
            running.kill().unwrap();
            running.wait().unwrap();
        }
    }

    pub fn run(&self, line: &str) -> Said {
        self.run_with(line, &[])
    }

    pub fn run_with(&self, line: &str, more: &[(&str, &str)]) -> Said {
        let output = self.command(line, more).output().unwrap();
        Said {
            code: output.status.code().unwrap(),
            out: String::from_utf8(output.stdout).unwrap(),
            problem: String::from_utf8(output.stderr).unwrap(),
        }
    }

    pub fn done(&self, line: &str) -> Said {
        let said = self.run(line);
        assert_eq!(said.code, 0, "{line}: {}", said.problem);
        said
    }

    #[track_caller]
    pub fn until(
        &self,
        line: &str,
        is_there: impl Fn(&Said) -> bool,
    ) -> impl Future<Output = Said> {
        meh_testing::until(async || self.run(line), is_there)
    }

    pub fn person(&self) -> &Client {
        self.person.as_ref().expect("nobody has joined yet")
    }

    pub async fn index(&self) -> Index {
        self.person().ask(GetIndex {}).await.unwrap()
    }

    #[track_caller]
    pub fn until_index(&self, is_wanted: impl Fn(&Index) -> bool) -> impl Future<Output = Index> {
        let looks = async || self.person().ask(GetIndex {}).await;
        let found = meh_testing::until(looks, move |index| index.as_ref().is_ok_and(&is_wanted));
        async { found.await.unwrap() }
    }

    pub async fn start_a_thread(&self, prompt: &str, title: &str) -> ThreadId {
        let is_up = |index: &Index| index.workers.values().next().is_some_and(|its| its.online);
        let index = self.until_index(is_up).await;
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
            message: None,
        };
        let client = self.person();
        client.post("/v1/threads", &start).await.unwrap()
    }

    #[track_caller]
    pub fn until_thread(
        &self,
        thread: ThreadId,
        is_wanted: impl Fn(&Summary) -> bool,
    ) -> impl Future<Output = Summary> {
        let its = move |index: &Index| Some(index.threads.get(&thread)?.summary.clone());
        let found = self.until_index(move |index| its(index).is_some_and(|its| is_wanted(&its)));
        async move { its(&found.await).unwrap() }
    }

    #[track_caller]
    pub fn until_in_a_turn(&self, thread: ThreadId) -> impl Future<Output = Summary> {
        self.until_thread(thread, |its| its.now().is_in_a_turn())
    }

    pub async fn until_it_asks(
        &self,
        thread: ThreadId,
    ) -> (QuestionId, Vec<String>, Option<usize>) {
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

    pub async fn answer(&self, thread: ThreadId, question: QuestionId, answer: &str) {
        let answer = answer.to_owned();
        let command = ThreadCommand::Answer { question, answer };
        self.tell(thread, command).await;
    }

    pub async fn archive(&self, thread: ThreadId) {
        let drop_folders = vec![];
        self.tell(thread, ThreadCommand::Archive { drop_folders })
            .await;
    }

    pub async fn tell(&self, thread: ThreadId, command: ThreadCommand) {
        let path = format!("/v1/threads/{thread}");
        let client = self.person();
        client.post::<Value>(&path, &command).await.unwrap();
    }

    pub async fn events(&self, thread: ThreadId) -> Vec<Event> {
        let path = format!("/v1/threads/{thread}/log?after=0&limit=200");
        self.person().get(&path).await.unwrap()
    }

    #[track_caller]
    pub fn until_event(
        &self,
        thread: ThreadId,
        is_it: impl Fn(&EventKind) -> bool,
    ) -> impl Future<Output = Vec<Event>> {
        let is_there = move |events: &Vec<Event>| events.iter().any(|event| is_it(&event.kind));
        meh_testing::until(async move || self.events(thread).await, is_there)
    }

    pub fn type_in_a_terminal(&self, line: &str, answer: &str) -> String {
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

    pub fn join_as_script(&self, name: &str) -> (PathBuf, Said) {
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
        let index = client.ask(GetIndex {}).await.unwrap();
        (client, index)
    }

    pub async fn change(&self, client: &Client, ops: impl IntoIterator<Item = Op>) {
        let index: Index = client.ask(GetIndex {}).await.unwrap();
        let own = client.paired().device;
        let signed = Signed::all(ops, index.newest, own, client.key());
        client.post::<Value>("/v1/changes", &signed).await.unwrap();
    }

    pub async fn with_a_project(self) -> Self {
        self.with_a_project_set_up_by(None).await
    }

    pub async fn with_a_project_set_up_by(mut self, script: Option<&str>) -> Self {
        let (client, index) = self.client("furnisher").await;
        self.person = Some(client.clone());
        let repo = self.folder.repository("home/api");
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

    pub fn use_tool(&self, own: &[(&str, String)], name: &str, arguments: Value) -> String {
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

    pub fn key_of_the_last_thread(&self) -> [(&'static str, String); 2] {
        let heard = std::fs::read_to_string(self.folder.join("home/heard")).unwrap();
        let mut starts = heard.lines().filter_map(|line| {
            let asked: Value = serde_json::from_str(line).ok()?;
            let its = &asked["params"]["env"];
            Some([its["MEH_SOCKET"].as_str()?, its["MEH_KEY"].as_str()?].map(str::to_owned))
        });
        let [socket, key] = starts.next_back().unwrap();
        [("MEH_SOCKET", socket), ("MEH_KEY", key)]
    }
    pub fn stop_runners(&self) {
        let run_dir = self.folder.join("home/.meh/run");
        let mut sockets = vec![];
        for entry in std::fs::read_dir(&run_dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("r-") && name.ends_with(".sock") {
                if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(entry.path()) {
                    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                    let _ = stream.write_all(
                        b"{\"frame\":\"req\",\"id\":1,\"body\":{\"op\":\"shutdown\"}}\n",
                    );
                    let mut line = String::new();
                    let _ = BufReader::new(stream).read_line(&mut line);
                }
                sockets.push(entry.path());
            }
        }
        if !sockets.is_empty() {
            meh_testing::blocks_until(
                || sockets.iter().any(|path| path.exists()),
                |&any_left| !any_left,
            );
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.stop();
        self.stop_runners();
        if std::thread::panicking() {
            let home = self.folder.join("home/.meh");
            crate::say_what_happened(&home, &self.folder.join("mehd.log"));
        }
    }
}

fn times_heard(place: &Place, text: &str) -> usize {
    let heard = std::fs::read_to_string(place.folder.join("home/heard")).unwrap_or_default();
    let sends = heard.lines().filter(|line| {
        let asked: Value = serde_json::from_str(line).unwrap_or_default();
        asked["method"] == "send" && asked["params"].to_string().contains(text)
    });
    sends.count()
}

pub async fn until_heard(place: &Place, text: &str, times: usize) {
    let heard = async || times_heard(place, text);
    meh_testing::until(heard, |heard| *heard >= times).await;
}
