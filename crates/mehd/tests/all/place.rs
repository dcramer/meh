use crate::asks::{Asks, change, checks_out, finds_accounts};
pub use meh_harness::now_ms;
use meh_link::{
    api::{
        Index, StartThread,
        devices::GetIndex,
        settings::{Change, SetupPart},
        threads::{AnswerQuestion, ArchiveThread, ListEvents},
    },
    build::sum_of,
    cli_error::{CliError, ErrorReason},
    client::{Client, Paired},
    keys::DeviceKey,
    release::{BuildNumber, VERSION, Version},
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ModelChoice},
    extension::ExtensionMetadata,
    id::{ProfileId, ProjectId, QuestionId, ThreadId},
    profile::{Account, Harness},
    system::System,
    thread::Summary,
};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const AGENT_THAT_FINISHES_WHEN_TOLD: &str = r#"#!/bin/sh
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$HOME/heard"
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"inspect"'*)
      if grep -q nobody "$HOME/.meh/accounts/claude/.claude.json" 2>/dev/null; then
        while [ -e "$HOME/holds-inspect" ]; do : > "$HOME/is-held"; sleep 0.05; done
      fi
      result='{"account":{"email":"dana@acme.dev","subscriptionType":"max"},"models":[{"value":"default","displayName":"Opus","description":"Most capable"}]}'
      [ ! -e "$HOME/signed-out" ] || result='{"account":{},"models":[]}' ;;
    *'"method":"ask"'*) result='"A title"' ;;
    *) result='{}' ;;
  esac
  [ -z "$id" ] || printf '{"id":%s,"result":%s}\n' "$id" "$result"
  run=$(printf '%s' "$line" | sed -n 's/.*"run":\([0-9]*\).*/\1/p')
  handover=$(printf '%s' "$line" | sed -n 's/.*"handover":"\([^"]*\)".*/\1/p')
  says() { printf '{"method":"message","params":{"run":%s,"message":{%s,"%s":"%s"}}}\n' "$run" "$1" "$2" "$handover"; }
  case "$line" in
    *'"method":"send"'*) says '"type":"user","isReplay":true' uuid ;;
    *'Wrap it up.'*) says '"type":"result","subtype":"success"' user_message_uuid ;;
  esac
done
"#;

const NO_SERVICE_MANAGER: &str = "#!/bin/sh\nexit 1\n";

const CLAUDE_VERSION: &str = "#!/bin/sh\necho '2.1.0 (Claude Code)'\n";

pub fn client_in(folder: &Path) -> Client {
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
    pub fn is_updated(&self) -> bool {
        let own = Version::own().name();
        let runs_it = format!(", your gateway, runs {own}");
        self.code == 0 && self.out.contains(&runs_it)
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|_| panic!("{}{}", self.out, self.problem))
    }

    pub fn reason(&self) -> Option<ErrorReason> {
        let said: Value = serde_json::from_str(&self.problem).unwrap();
        let problem: CliError = serde_json::from_value(said["error"].clone()).unwrap();
        assert_eq!(problem.exit as i32, self.code, "{}", self.problem);
        problem.reason
    }
}

pub struct Place {
    pub folder: meh_testing::TestDir,
    pub port: crate::Port,
    pub running: Option<Child>,
    pub person: Option<Client>,
}

pub async fn once_its_up(client: &Client) -> Index {
    let looks = async || client.ask(GetIndex::OURS).await;
    let is_up = |index: &Index| index.workers.values().next().is_some_and(|its| its.online);
    let found = meh_testing::until(looks, |index| index.as_ref().is_ok_and(is_up));
    found.await.unwrap()
}

impl Place {
    pub fn new() -> Self {
        Self::within(meh_testing::TestDir::new())
    }

    pub fn within(folder: meh_testing::TestDir) -> Self {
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
        program("bin/node", AGENT_THAT_FINISHES_WHEN_TOLD);
        program("agents/claude.mjs", "");
        program(
            "agents/node_modules/@anthropic-ai/claude/claude",
            CLAUDE_VERSION,
        );
        std::fs::create_dir_all(place.folder.join("home")).unwrap();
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

    pub fn claudes_folder(&self) -> PathBuf {
        self.folder.join("home/.meh/accounts/claude")
    }

    fn has_claude_signed_in(&self) {
        let folder = self.claudes_folder();
        std::fs::create_dir_all(&folder).unwrap();
        for file in [".credentials.json", ".claude.json"] {
            let file = folder.join(file);
            if !file.exists() {
                std::fs::write(file, "{}").unwrap();
            }
        }
    }

    pub fn start_with(&mut self, more: &[(&str, &str)]) {
        self.has_claude_signed_in();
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
        self.person().ask(GetIndex::OURS).await.unwrap()
    }

    #[track_caller]
    pub fn until_index(&self, is_wanted: impl Fn(&Index) -> bool) -> impl Future<Output = Index> {
        let looks = async || self.person().ask(GetIndex::OURS).await;
        let found = meh_testing::until(looks, move |index| index.as_ref().is_ok_and(&is_wanted));
        async { found.await.unwrap() }
    }

    pub async fn start_a_thread(&self, prompt: &str, title: &str) -> ThreadId {
        let index = once_its_up(self.person()).await;
        let start = StartThread {
            id: ThreadId::made_at(now_ms()),
            on: Where::Computer {
                id: *index.workers.keys().next().unwrap(),
            },
            target: (*index.state.projects.keys().next().unwrap()).into(),
            profile: *index.state.profiles.keys().next().unwrap(),
            choice: ModelChoice {
                model: "default".into(),
                effort: None,
            },
            content: vec![Block::text(prompt)],
            parent: None,
            sender: None,
            artifact: None,
            title: Some(title.into()),
            notes: ExtensionMetadata::new(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        };
        let client = self.person();
        client.ask(start).await.unwrap().thread
    }

    #[track_caller]
    pub fn until_thread(
        &self,
        thread: ThreadId,
        is_wanted: impl Fn(&Summary) -> bool,
    ) -> impl Future<Output = Summary> {
        let its = move |index: &Index| {
            let listed = index.threads.get(&thread)?;
            let is_up = index.workers.get(&listed.worker)?.online;
            is_up.then(|| listed.summary.clone())
        };
        let found = self.until_index(move |index| its(index).is_some_and(|its| is_wanted(&its)));
        async move { its(&found.await).unwrap() }
    }

    #[track_caller]
    pub fn until_in_a_turn(&self, thread: ThreadId) -> impl Future<Output = Summary> {
        self.until_thread(thread, |its| its.now().is_in_a_turn())
    }

    pub async fn ends_its_turn(&self, thread: ThreadId, own: &[(&str, String)]) {
        let ended = |events: &Vec<Event>| {
            let its = events.iter().map(|event| &event.kind);
            its.filter(|kind| matches!(kind, EventKind::TurnFinished { .. }))
                .count()
        };
        let before = ended(&self.events(thread).await);
        let message = json!({"thread": thread.to_string(), "message": "Wrap it up."});
        self.use_tool(own, "thread_send", message);
        let own: Vec<_> = own.iter().map(|(name, its)| (*name, &**its)).collect();
        let finishes_a_tool = async || {
            assert_eq!(self.run_with("mehd hook", &own).json(), json!({}));
            self.events(thread).await
        };
        meh_testing::until(finishes_a_tool, |events| ended(events) > before).await;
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
        let answered = AnswerQuestion {
            thread,
            question,
            answer: answer.to_owned(),
        };
        self.person().ask(answered).await.unwrap();
    }

    pub async fn archive(&self, thread: ThreadId) {
        self.person().ask(ArchiveThread { thread }).await.unwrap();
    }

    pub async fn events(&self, thread: ThreadId) -> Vec<Event> {
        let asked = ListEvents {
            thread,
            after: 0,
            limit: Some(200),
            whole: false,
            widgets: false,
        };
        self.person().ask(asked).await.unwrap().items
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

    pub fn type_in_a_terminal(&self, line: &str, more: &[(&str, &str)], answer: &str) -> String {
        let words = shlex::split(line).unwrap();
        let mut command = CommandBuilder::new(self.folder.join("bin").join(&words[0]));
        command.args(&words[1..]);
        command.cwd(&self.folder);
        command.env_clear();
        for (name, value) in self.environment() {
            command.env(name, value);
        }
        for (name, value) in more {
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
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => said.extend_from_slice(&chunk[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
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
        let index = once_its_up(&client).await;
        (client, index)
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
            Asks::Project {
                id: project,
                name: "api".into(),
            },
            Asks::Set(Change::SetUpWorktrees {
                project,
                part: SetupPart::Script(script.map(str::to_owned)),
            }),
            Asks::Profile {
                id: profile,
                harness: Harness::ClaudeCode,
                account: Account::Subscription {
                    email: Some("dana@acme.dev".into()),
                    plan: Some("max".into()),
                    organization: None,
                },
            },
        ];
        change(&client, ops).await;
        let worker = index.workers.keys().next().unwrap();
        checks_out(&client, *worker, project, &repo).await;
        finds_accounts(&client, *worker).await;
        self.until_index(is_signed_in).await;
        self
    }

    pub fn use_tool(&self, own: &[(&str, String)], name: &str, arguments: Value) -> String {
        let content = self.tool_answer(own, name, arguments);
        let text = content[0]["text"].as_str();
        text.unwrap_or_else(|| panic!("{content}")).to_owned()
    }

    pub fn tool_answer(&self, own: &[(&str, String)], name: &str, arguments: Value) -> Value {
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
        let mut answer: Value = serde_json::from_str(&answer).unwrap();
        answer["result"]["content"].take()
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

    pub fn has_its_own_mehd(&self) -> PathBuf {
        let mehd = self.folder.join("bin/mehd");
        std::fs::remove_file(&mehd).unwrap();
        let mut strip = Command::new("strip");
        let strip = strip.arg("-o").arg(&mehd).arg(env!("CARGO_BIN_EXE_mehd"));
        assert!(strip.status().unwrap().success());
        mehd
    }

    pub fn has_a_newer_mehd_built(&self) -> Vec<u8> {
        let folder = self.folder.join("built");
        std::fs::create_dir(&folder).unwrap();
        let name = System::OF_THE_MEHD_HERE.mehd();
        let built = folder.join(name);
        std::fs::copy(self.has_its_own_mehd(), &built).unwrap();
        let mut file = std::fs::File::options().append(true).open(&built).unwrap();
        file.write_all(b"newer").unwrap();
        let newer = std::fs::read(&built).unwrap();
        let keys = option_env!("MEH_RELEASE_KEYS").unwrap_or_default();
        let keys: String = keys
            .split_whitespace()
            .map(|key| format!("key {key}\n"))
            .collect();
        let list = format!(
            "mehd {}\nbuild {}\nfor dev\n{keys}{}  {name}  {}\n",
            VERSION,
            BuildNumber::own(),
            sum_of(&built).unwrap(),
            newer.len()
        );
        std::fs::write(folder.join("release.txt"), list).unwrap();
        newer
    }

    pub fn stop_runners(&self) {
        let ends = || {
            self.tell_runners_to_end();
            self.runners()
        };
        meh_testing::blocks_until(ends, String::is_empty);
    }

    fn runners(&self) -> String {
        let its = format!(
            "runner .*--home {}",
            self.folder.join("home/.meh").display()
        );
        let found = Command::new("pgrep").args(["-f", "--", &its]).output();
        String::from_utf8(found.unwrap().stdout).unwrap()
    }

    fn tell_runners_to_end(&self) {
        let run_dir = self.folder.join("home/.meh/run");
        for entry in std::fs::read_dir(&run_dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("r-")
                && name.ends_with(".sock")
                && let Ok(mut stream) = std::os::unix::net::UnixStream::connect(entry.path())
            {
                let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                let _ = stream
                    .write_all(b"{\"frame\":\"req\",\"id\":1,\"body\":{\"op\":\"shutdown\"}}\n");
                let mut line = String::new();
                let _ = BufReader::new(stream).read_line(&mut line);
            }
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.stop();
        self.stop_runners();
        if std::thread::panicking() {
            let home = self.folder.join("home/.meh");
            let mut logs = vec![self.folder.join("mehd.log"), home.join("mehd.log")];
            let others = std::fs::read_dir(&*self.folder).into_iter().flatten();
            let others = others.flatten().map(|other| other.path().join("mehd.log"));
            logs.extend(others.filter(|log| log.exists()));
            crate::say_what_happened(&home, &logs);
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

#[test]
fn a_runner_that_only_just_starts_ends_with_its_place() {
    let place = Place::new();
    let home = place.folder.join("home/.meh");
    let mehd = env!("CARGO_BIN_EXE_mehd");
    let mut runner = place.command("mehd runner --id just-now", &[]);
    let runner = runner.arg("--home").arg(&home).args(["--program", mehd]);
    let mut runner = runner.spawn().unwrap();
    drop(place);
    meh_testing::blocks_until(|| runner.try_wait().unwrap(), Option::is_some);
}
