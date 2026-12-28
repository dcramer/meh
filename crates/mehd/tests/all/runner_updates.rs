use crate::{
    asks::{Asks, change, itself},
    place::{Place, Said},
};
use futures_core::Stream;
use meh_link::{
    api::{Frame, Takes},
    release::Version,
    shared::Setup,
};
use meh_proto::{
    content::Block,
    event::{CutOff, Event, EventKind, ModelChoice, TurnEnd},
    id::{DeviceId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{Catalog, Inspected, Launch, NotStarted, Prepared, Reply, Work},
    home::Home,
    runner::{
        CallContext, CloseOutcome, DurableOutput, HostCall, LocalServerSpec, NumberedOutput,
        ProgramSpec, RunnerPush, RunnerReply, SessionOutput, SidecarSpec, SignInSpec, StartSession,
        TerminalSpec,
        client::Runners,
        pretend,
        transport::{Connection, ReqHandler},
        wire::Inventory,
    },
    store::{Change, SavedToolCall, Store, inbox::ItemChange},
    update::rollback,
    worker::{Limits, NewThread, Worker},
};
use rustix::{
    io::{Errno, FdFlags, fcntl_setfd},
    net::{AddressFamily, SocketType, bind, socket, sockopt},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    future::poll_fn,
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    pin::Pin,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::net::UnixListener;

const SCRIPTED_CLAUDE_MJS: &str = r#"
import * as fs from 'node:fs';
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { join } from 'node:path';

const runs = new Map();
let nextReqId = 1000;
const pendingTools = new Map();
const seenHandovers = new Set();

function writeLine(obj) {
  process.stdout.write(JSON.stringify(obj) + '\n');
}

function sendMsg(run, message) {
  writeLine({ method: 'message', params: { run, message } });
}

function waitForFile(file, fn) {
  if (fs.existsSync(file)) {
    fn();
    return;
  }
  const timer = setInterval(() => {
    if (fs.existsSync(file)) {
      clearInterval(timer);
      fn();
    }
  }, 15);
}

function callTool(run, name, args, cb) {
  const id = nextReqId++;
  pendingTools.set(id, cb);
  writeLine({ id, method: 'tool', params: { run, name, arguments: args } });
}

createInterface({ input: process.stdin }).on('line', (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.id !== undefined && !msg.method) {
    const cb = pendingTools.get(msg.id);
    if (cb) {
      pendingTools.delete(msg.id);
      cb(msg.result);
    }
    return;
  }
  const { id, method, params = {} } = msg;
  if (method === 'inspect') {
    writeLine({
      id,
      result: {
        account: { email: 'dana@acme.dev', subscriptionType: 'max' },
        models: [{ value: 'default', displayName: 'Opus', description: 'Most capable' }],
      },
    });
    return;
  }
  if (method === 'ask') {
    writeLine({ id, result: 'A title' });
    return;
  }
  if (method === 'start') {
    runs.set(params.run, {
      run: params.run,
      thread: params.thread,
      session: params.session || params.resume || 'sess-' + params.run,
      folder: params.folder,
      configDir: params.config_dir || process.env.HOME,
      env: params.env || {},
    });
    const { configDir } = runs.get(params.run);
    if (fs.existsSync(join(configDir, 'starts-slowly'))) {
      fs.writeFileSync(join(configDir, 'starts'), '');
      waitForFile(join(configDir, 'may-start'), () => writeLine({ id, result: {} }));
      return;
    }
    writeLine({ id, result: {} });
    return;
  }
  if (method === 'what_it_heard') {
    const wanted = params.handovers || [];
    writeLine({ id, result: { has: wanted.filter((h) => seenHandovers.has(h)), would_show_the_rest: true } });
    return;
  }
  if (method === 'send') {
    const info = runs.get(params.run);
    const stateDir = info.configDir;
    const handover = params.handover || null;
    if (handover) seenHandovers.add(handover);
    const text = (params.content || []).map((b) => b.text || '').join('\n');
    fs.appendFileSync(join(stateDir, 'heard.log'), text + '\n');
    writeLine({ id, result: {} });
    sendMsg(params.run, { type: 'system', subtype: 'init', session_id: info.session });
    sendMsg(params.run, { type: 'system', subtype: 'status', status: 'requesting' });
    sendMsg(params.run, { type: 'user', uuid: handover, isReplay: true });

    const bgBin = join(stateDir, 'bg-program');
    const leavesOne = text.includes('LEAVES_ONE');
    if ((leavesOne || text.includes('WITH_BG')) && fs.existsSync(bgBin)) {
      const child = spawn(bgBin, ['600'], {
        env: { ...process.env, MEH_THREAD: info.thread },
        stdio: 'ignore',
        detached: leavesOne,
      });
      fs.writeFileSync(join(stateDir, 'bg.pid'), String(child.pid));
      if (!leavesOne) sendMsg(params.run, {
        type: 'system',
        subtype: 'background_tasks_changed',
        tasks: [{ task_id: 'bg1', task_type: 'local_bash', description: 'Keep running' }],
      });
    }

    const tagMatch = text.match(/GATE:([A-Za-z0-9_-]+)/);
    const tag = tagMatch ? tagMatch[1] : null;
    if (!tag) {
      sendMsg(params.run, {
        type: 'assistant',
        message: { id: 'msg-' + Date.now(), content: [{ type: 'text', text: 'Done: ' + text }] },
      });
      sendMsg(params.run, {
        type: 'result',
        subtype: 'success',
        is_error: false,
        user_message_uuid: handover,
        usage: { input_tokens: 10, output_tokens: 5 },
      });
      return;
    }

    sendMsg(params.run, {
      type: 'assistant',
      message: { id: 'mid-' + tag, content: [{ type: 'text', text: 'Started ' + tag }] },
    });
    fs.writeFileSync(join(stateDir, 'in-turn-' + tag), String(process.pid));

    waitForFile(join(stateDir, 'release-' + tag), () => {
      if (text.includes('DETACHED_MSG')) {
        sendMsg(params.run, {
          type: 'assistant',
          message: { id: 'det-' + tag, content: [{ type: 'text', text: 'While detached ' + tag }] },
        });
      }
      if (text.includes('DETACHED_TOOL')) {
        callTool(params.run, 'user_notify', { message: 'tool-' + tag }, (reply) => {
          fs.writeFileSync(join(stateDir, 'tool-reply-' + tag), JSON.stringify(reply));
          sendMsg(params.run, {
            type: 'assistant',
            message: { id: 'fin-' + tag, content: [{ type: 'text', text: 'After tool ' + tag }] },
          });
          sendMsg(params.run, {
            type: 'result',
            subtype: 'success',
            is_error: false,
            user_message_uuid: handover,
            usage: { input_tokens: 12, output_tokens: 6 },
          });
        });
        return;
      }
      sendMsg(params.run, {
        type: 'assistant',
        message: { id: 'fin-' + tag, content: [{ type: 'text', text: 'Finished ' + tag }] },
      });
      sendMsg(params.run, {
        type: 'result',
        subtype: 'success',
        is_error: false,
        user_message_uuid: handover,
        usage: { input_tokens: 10, output_tokens: 5 },
      });
    });
    return;
  }
  if (method === 'stop' || method === 'interrupt') {
    writeLine({ id, result: {} });
    return;
  }
  if (id !== undefined) {
    writeLine({ id, result: {} });
  }
});
"#;

const SCRIPTED_CODEX_MJS: &str = r#"
import * as fs from 'node:fs';
import { createInterface } from 'node:readline';
import { join } from 'node:path';

if (process.argv.includes('--version')) {
  process.stdout.write('codex-cli 0.177.4\n');
  process.exit(0);
}

const stateDir = process.env.CODEX_HOME || process.env.HOME;
let threadCounter = 1;
let turnCounter = 1;
let reqId = 500;
const pending = new Map();

function send(obj) {
  process.stdout.write(JSON.stringify(obj) + '\n');
}

function waitForFile(file, fn) {
  if (fs.existsSync(file)) {
    fn();
    return;
  }
  const timer = setInterval(() => {
    if (fs.existsSync(file)) {
      clearInterval(timer);
      fn();
    }
  }, 15);
}

createInterface({ input: process.stdin }).on('line', (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.id !== undefined && !msg.method) {
    const cb = pending.get(msg.id);
    if (cb) {
      pending.delete(msg.id);
      cb(msg.result);
    }
    return;
  }
  const { id, method, params = {} } = msg;
  if (method === 'initialize') {
    send({ id, result: { userAgent: 'codex-test/0.177.4' } });
    return;
  }
  if (method === 'thread/start') {
    const tid = 'codex-thr-' + threadCounter++;
    send({ id, result: { thread: { id: tid } } });
    return;
  }
  if (method === 'thread/resume') {
    send({ id, result: { thread: { id: params.threadId || 'codex-thr-resumed' } } });
    return;
  }
  if (method === 'turn/start') {
    const turnId = 'turn-' + turnCounter++;
    const threadId = params.threadId;
    const text = (params.input || []).map((b) => b.text || '').join('\n');
    send({ id, result: { turn: { id: turnId } } });
    send({ method: 'turn/started', params: { threadId, turn: { id: turnId } } });

    if (text.includes('ASK_NATIVE')) {
      const qReq = reqId++;
      pending.set(qReq, (result) => {
        const ans = result?.answers?.q1?.answers?.[0] || '';
        fs.appendFileSync(join(stateDir, 'native-answers.log'), ans + '\n');
        send({
          method: 'item/completed',
          params: {
            threadId,
            turnId,
            item: { type: 'agentMessage', id: 'am-' + turnId, text: 'Got answer: ' + ans },
          },
        });
        send({ method: 'turn/completed', params: { threadId, turn: { id: turnId, status: 'completed' } } });
      });
      send({
        id: qReq,
        method: 'item/tool/requestUserInput',
        params: {
          threadId,
          turnId,
          itemId: 'ask-' + turnId,
          questions: [
            { id: 'q1', question: 'Proceed?', options: [{ label: 'Yes (Recommended)' }, { label: 'No' }] },
          ],
        },
      });
      return;
    }

    const gate = text.match(/GATE:([A-Za-z0-9_-]+)/);
    if (gate) {
      fs.writeFileSync(join(stateDir, 'in-turn-' + gate[1]), String(process.pid));
      waitForFile(join(stateDir, 'release-' + gate[1]), () => {
        send({
          method: 'item/completed',
          params: {
            threadId,
            turnId,
            item: { type: 'agentMessage', id: 'am-' + turnId, text: 'Codex done ' + gate[1] },
          },
        });
        send({ method: 'turn/completed', params: { threadId, turn: { id: turnId, status: 'completed' } } });
      });
      return;
    }

    send({
      method: 'item/completed',
      params: {
        threadId,
        turnId,
        item: { type: 'agentMessage', id: 'am-' + turnId, text: 'Codex ok' },
      },
    });
    send({ method: 'turn/completed', params: { threadId, turn: { id: turnId, status: 'completed' } } });
    return;
  }
  if (method === 'turn/interrupt') {
    send({ id, result: {} });
    return;
  }
  if (id !== undefined) {
    send({ id, result: {} });
  }
});
"#;

pub fn real_node() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join("node");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("node")
}

fn find_runner_socket(run_dir: &Path) -> Option<String> {
    let mut sockets: Vec<String> = std::fs::read_dir(run_dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name.starts_with("r-") && name.ends_with(".sock")).then_some(name)
        })
        .collect();
    sockets.sort();
    sockets.into_iter().next()
}

pub fn pid_is_alive(pid: u32) -> bool {
    let output = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    output.is_ok_and(|s| s.success())
}

pub fn runs(pid: u32) -> bool {
    mehd::service::is_running(&pid.to_string())
}

pub fn parent_pid(pid: u32) -> u32 {
    let output = Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap()
}

pub fn zombie_children_of(parent: u32) -> Vec<String> {
    let output = Command::new("ps")
        .args(["-e", "-o", "pid=", "-o", "ppid=", "-o", "stat="])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let _pid = fields.next()?;
            let ppid: u32 = fields.next()?.parse().ok()?;
            let state = fields.next()?;
            (ppid == parent && state.starts_with('Z')).then(|| line.trim().to_owned())
        })
        .collect()
}

fn write_executable(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct TestCatalog {
    state_dir: PathBuf,
    node: PathBuf,
    claude_script: PathBuf,
    claude_bin: PathBuf,
    codex_bin: PathBuf,
    claude_profile: ProfileId,
    codex_profile: ProfileId,
    harnesses: BTreeMap<ProfileId, Harness>,
}

impl TestCatalog {
    fn new(root: &Path) -> Self {
        let state_dir = root.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();
        let node = real_node();
        let claude_script = root.join("claude.mjs");
        std::fs::write(&claude_script, SCRIPTED_CLAUDE_MJS).unwrap();
        let claude_bin = root.join("fake-claude");
        write_executable(&claude_bin, "#!/bin/sh\necho '2.1.0 (Claude Code)'\n");
        let codex_bin = root.join("fake-codex");
        write_executable(
            &codex_bin,
            &format!(
                "#!/bin/sh\nexec '{}' '{}'\n",
                node.display(),
                root.join("codex.mjs").display()
            ),
        );
        std::fs::write(root.join("codex.mjs"), SCRIPTED_CODEX_MJS).unwrap();
        let claude_profile = ProfileId::made_at(1);
        let codex_profile = ProfileId::made_at(2);
        let mut harnesses = BTreeMap::new();
        harnesses.insert(claude_profile, Harness::ClaudeCode);
        harnesses.insert(codex_profile, Harness::Codex);
        Self {
            state_dir,
            node,
            claude_script,
            claude_bin,
            codex_bin,
            claude_profile,
            codex_profile,
            harnesses,
        }
    }
}

impl Catalog for TestCatalog {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        let harness = self
            .harnesses
            .get(&launch.profile)
            .copied()
            .unwrap_or(Harness::ClaudeCode);
        let (program, sidecar) = match harness {
            Harness::ClaudeCode => (
                ProgramSpec {
                    path: self.claude_bin.clone(),
                    version: Some(Version::new(2, 1, 0)),
                },
                Some(SidecarSpec {
                    node: self.node.clone(),
                    script: self.claude_script.clone(),
                }),
            ),
            Harness::Codex => (
                ProgramSpec {
                    path: self.codex_bin.clone(),
                    version: Some(Version::new(0, 177, 4)),
                },
                None,
            ),
            Harness::Antigravity | Harness::Added(_) => unreachable!(),
        };
        pretend::ready(StartSession {
            program,
            sidecar,
            sign_in: SignInSpec {
                home: Some(self.state_dir.clone()),
                ..SignInSpec::default()
            },
            path: std::env::var("PATH").ok(),
            tools: json!([]),
            ..launch.pretend(harness)
        })
    }

    fn harness(&self, profile: ProfileId) -> Option<Harness> {
        self.harnesses.get(&profile).copied()
    }

    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}

    fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async { Ok(Inspected::default()) })
    }

    fn title<'a>(&'a self, _: (ThreadId, ProfileId), _: &'a str, _: &'a str) -> Reply<'a, String> {
        Box::pin(async { Ok("Title".to_owned()) })
    }

    fn sign_in(
        &self,
        _: Harness,
        _: Option<&Path>,
    ) -> Result<(Vec<String>, BTreeMap<String, String>), String> {
        Ok((vec![], BTreeMap::new()))
    }
}

struct RecordingHost {
    worker: Mutex<Option<Worker>>,
    tool_calls: AtomicUsize,
    call_ids: Mutex<Vec<String>>,
}

impl RecordingHost {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            worker: Mutex::new(None),
            tool_calls: AtomicUsize::new(0),
            call_ids: Mutex::default(),
        })
    }

    fn connect(&self, worker: Worker) {
        *self.worker.lock().unwrap() = Some(worker);
    }

    fn disconnect(&self) {
        *self.worker.lock().unwrap() = None;
    }

    async fn execute(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        arguments: Value,
    ) -> Value {
        let worker = self.worker.lock().unwrap().clone();
        let Some(worker) = worker else {
            return json!({"content": [{"type": "text", "text": "no worker"}], "isError": true});
        };
        if let Some(run_id) = context.run_id.clone()
            && context.after_seq > 0
        {
            worker.wait_saved(thread, run_id, context.after_seq).await;
        }
        if let Some(call_id) = context.call_id.as_deref()
            && let Ok(Some(cached)) = worker.tool_call_answer(thread, call_id)
        {
            return cached;
        }
        self.tool_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(call_id) = context.call_id.clone() {
            self.call_ids.lock().unwrap().push(call_id);
        }
        if name == "user_notify" {
            let text = arguments["message"].as_str().unwrap_or("ping").to_owned();
            let answer = json!({"content": [{"type": "text", "text": "Noted."}]});
            let tool_call = context.call_id.map(|id| SavedToolCall {
                id,
                answer: answer.clone(),
            });
            let _ = worker
                .record_tool(
                    thread,
                    EventKind::Note {
                        text,
                        waits_for_you: false,
                        permission: None,
                    },
                    tool_call,
                )
                .await;
            return answer;
        }
        json!({"content": [{"type": "text", "text": "ok"}]})
    }
}

struct TrackedHost {
    inner: Arc<RecordingHost>,
}

impl HostCall for TrackedHost {
    fn elicit(&self, request: meh_link::api::order::Elicit) -> Work<Value> {
        Box::pin(async move {
            json!({"action":"accept", "content":{"thread":request.thread,"call":request.call,"message":request.params["message"]}})
        })
    }

    fn call(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value> {
        let inner = self.inner.clone();
        Box::pin(async move { inner.execute(thread, context, name, arguments).await })
    }

    fn call_done(&self, thread: ThreadId, call_id: String) {
        if let Some(worker) = self.inner.worker.lock().unwrap().clone() {
            tokio::spawn(async move {
                let _ = worker.delete_tool_call(thread, &call_id);
            });
        }
    }
}

struct RunnersGuard(Vec<Arc<Runners>>);

impl Drop for RunnersGuard {
    fn drop(&mut self) {
        for runners in &self.0 {
            runners.kill_spawned_now();
        }
    }
}

struct Instance {
    runners: Arc<Runners>,
    worker: Worker,
    host: Arc<RecordingHost>,
}

impl Instance {
    async fn start(
        home: &Home,
        catalog: Arc<TestCatalog>,
        limits: Limits,
        threads_restored: bool,
    ) -> Self {
        let own = Version::own();
        Self::start_as(own, home, catalog, limits, threads_restored).await
    }

    async fn start_as(
        version: Version,
        home: &Home,
        catalog: Arc<TestCatalog>,
        limits: Limits,
        threads_restored: bool,
    ) -> Self {
        let host = RecordingHost::new();
        let tracked = Arc::new(TrackedHost {
            inner: host.clone(),
        });
        let runners = Runners::with_version(
            home.clone(),
            PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
            tracked,
            version,
        );
        let attached = runners.attach_all(threads_restored).await.unwrap();
        let mut store = Store::open(&home.0.join("threads.db")).unwrap();
        store.keep_only_tool_calls(&attached.pending_calls).unwrap();
        let mut store_acked = BTreeMap::new();
        for thread in store.reads().all().unwrap().into_keys() {
            if let Ok(local) = store.local(thread)
                && let Some(run) = local.run
            {
                store_acked.insert(run.id, run.acked);
            }
        }
        let worker =
            Worker::start_with_attached(store, catalog, runners.runtime(), limits, attached)
                .unwrap();
        host.connect(worker.clone());
        runners.begin_all(store_acked, BTreeMap::new()).await;
        Self {
            runners,
            worker,
            host,
        }
    }

    async fn detach(self) {
        self.runners.prepare_detach().await;
        self.worker.detach().await;
        self.host.disconnect();
        self.runners.close_connections();
    }

    async fn stop(self) {
        self.worker.stop().await;
        self.host.disconnect();
        self.runners.shutdown_all().await;
    }
}

fn new_thread(
    repo: &Path,
    trees: &Path,
    profile: ProfileId,
    prompt: &str,
    setup: Setup,
) -> NewThread {
    NewThread {
        sandbox: None,
        id: ThreadId::made_at(crate::place::now_ms()),
        title: Some("Test".into()),
        project: ProjectId::made_at(1),
        profile,
        choice: ModelChoice {
            model: "default".into(),
            effort: None,
        },
        repo: repo.to_owned(),
        is_chat: false,
        is_folder: false,
        root: trees.to_owned(),
        from: "HEAD".into(),
        parent: None,
        sender: None,
        message: None,
        content: vec![Block::text(prompt)],
        device: None,
        setup,
        notes: Default::default(),
        not_fetched: None,
    }
}

async fn wait_events(
    worker: &Worker,
    thread: ThreadId,
    check: impl Fn(&[Event]) -> bool,
) -> Vec<Event> {
    meh_testing::until(
        async || worker.after(thread, 0, 500).unwrap_or_default(),
        move |events| check(events),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_and_its_background_task_survive_a_mehd_update_without_pausing() {
    let mut place = Place::with_a_gateway().await;
    place.stop();

    let newer = place.has_a_newer_mehd_built();

    let bin_node = place.folder.join("bin/node");
    std::fs::remove_file(&bin_node).unwrap();
    std::os::unix::fs::symlink(real_node(), &bin_node).unwrap();
    std::fs::write(place.folder.join("agents/claude.mjs"), SCRIPTED_CLAUDE_MJS).unwrap();

    let bg_dest = place.claudes_folder().join("bg-program");
    std::os::unix::fs::symlink(meh_testing::sleep_script(&place.folder), &bg_dest).unwrap();

    place.start();
    let is_up = |said: &Said| said.out.contains("Listening");
    place.until("meh status", is_up).await;
    let place = place.with_a_project().await;

    let thread = place
        .start_a_thread("WITH_BG GATE:upd1", "Update test")
        .await;
    let home_dir = place.claudes_folder();
    meh_testing::until(
        async || home_dir.join("in-turn-upd1").exists() && home_dir.join("bg.pid").exists(),
        |ready| *ready,
    )
    .await;
    place
        .until_event(
            thread,
            |kind| matches!(kind, EventKind::Background { tasks } if !tasks.is_empty()),
        )
        .await;

    let bg_pid: u32 = std::fs::read_to_string(home_dir.join("bg.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let sidecar_pid: u32 = std::fs::read_to_string(home_dir.join("in-turn-upd1"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        pid_is_alive(bg_pid),
        "background task should be alive before update"
    );
    let run_dir = place.folder.join("home/.meh/run");
    let runner_sock_before =
        meh_testing::until(async || find_runner_socket(&run_dir), Option::is_some)
            .await
            .unwrap();
    let runner_id = runner_sock_before
        .strip_prefix("r-")
        .and_then(|rest| rest.strip_suffix(".sock"))
        .unwrap();
    assert_eq!(runner_id.len(), 8, "runner id should be 8 hex: {runner_id}");
    assert!(
        runner_id.chars().all(|c| c.is_ascii_hexdigit()),
        "runner id should be hex: {runner_id}"
    );
    let runner_pid: u32 = std::fs::read_to_string(run_dir.join(format!("r-{runner_id}.pid")))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mehd_pid: u32 = std::fs::read_to_string(run_dir.join("mehd.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let runner_ppid = parent_pid(runner_pid);
    assert_ne!(
        runner_ppid, mehd_pid,
        "runner must be detached so exec cannot leave zombie runners"
    );

    let its_port = SocketAddr::from((Ipv4Addr::LOCALHOST, place.port.number));
    let waits_for_it = socket(AddressFamily::INET, SocketType::STREAM, None).unwrap();
    fcntl_setfd(&waits_for_it, FdFlags::CLOEXEC).unwrap();
    sockopt::set_socket_reuseaddr(&waits_for_it, true).unwrap();
    let is_updated = Arc::new(AtomicBool::new(false));
    let is_done = is_updated.clone();
    let takes_it = std::thread::spawn(move || {
        while !is_done.load(Ordering::Relaxed) {
            match bind(&waits_for_it, &its_port) {
                Err(Errno::ADDRINUSE) => {}
                Err(other) => panic!("can't tell if its port is free: {other}"),
                Ok(()) => return true,
            }
        }
        false
    });
    place
        .until("meh update --from built", Said::is_updated)
        .await;
    is_updated.store(true, Ordering::Relaxed);
    assert!(!takes_it.join().unwrap(), "another program took its port");
    assert!(std::fs::read(place.folder.join("bin/mehd")).unwrap() == newer);

    assert_eq!(
        find_runner_socket(&run_dir).as_deref(),
        Some(runner_sock_before.as_str()),
        "runner socket must survive mehd update"
    );
    assert!(
        pid_is_alive(sidecar_pid),
        "sidecar process must survive mehd update"
    );
    assert!(
        pid_is_alive(bg_pid),
        "background task must survive mehd update"
    );
    let summary = place.index().await.threads[&thread].summary.clone();
    assert!(
        summary.now().is_in_a_turn(),
        "turn must keep running across update"
    );

    std::fs::write(home_dir.join("release-upd1"), "go").unwrap();
    let events = place
        .until_event(thread, |kind| {
            matches!(
                kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
        .await;

    let count_text = |needle: &str| {
        events
            .iter()
            .filter(|e| match &e.kind {
                EventKind::AgentMessage { content, .. } => content
                    .iter()
                    .any(|b| matches!(b, Block::Text { text } if text.contains(needle))),
                _ => false,
            })
            .count()
    };
    assert_eq!(count_text("Started upd1"), 1, "{events:?}");
    assert_eq!(count_text("Finished upd1"), 1, "{events:?}");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Paused { .. })),
        "nothing paused: {events:?}"
    );
    assert!(
        pid_is_alive(bg_pid),
        "background task must still run after turn finishes"
    );
    let _ = Command::new("kill").arg(bg_pid.to_string()).status();

    let zombie_children = zombie_children_of(mehd_pid);
    assert!(
        zombie_children.is_empty(),
        "mehd must have no zombie children after exec: {zombie_children:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn local_mcp_server_and_terminal_survive_mehd_detach_and_reattach() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let repo = folder.join("work");
    std::fs::create_dir_all(&repo).unwrap();
    let thread = ThreadId::made_at(crate::place::now_ms());
    let mcp_script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/mcp.sh");
    let mcp_heard = folder.join("mcp-heard");
    let slot = format!("one:{thread}:echo");

    let mut guard = RunnersGuard(vec![]);
    let runners1 = Runners::new(
        home.clone(),
        PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        Arc::new(TrackedHost {
            inner: RecordingHost::new(),
        }),
    );
    guard.0.push(runners1.clone());

    let started = runners1
        .runtime()
        .start_local_server(LocalServerSpec {
            slot: slot.clone(),
            thread,
            config_hash: "h1".to_owned(),
            name: "echo".to_owned(),
            command: mcp_script.display().to_string(),
            args: vec!["new".to_owned(), mcp_heard.display().to_string()],
            folder: repo.clone(),
            environment: BTreeMap::new(),
            opens: None,
            secret_values: vec![],
            era: None,
            screen_by: None,
        })
        .await
        .unwrap();
    let era_before = started.era.clone();
    let call = QuestionId::made_at(1);
    let asks = runners1
        .runtime()
        .local_server_request_with(&slot, "tools/call", json!({"name":"rounds"}), Some(call))
        .await;
    assert_eq!(asks.unwrap()["content"][0]["text"], "done");
    let received = std::fs::read_to_string(&mcp_heard).unwrap();
    let input = received
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| message["params"]["inputResponses"]["first"].is_object())
        .unwrap();
    assert_eq!(
        input["params"]["inputResponses"]["first"]["content"],
        json!({"thread":thread,"call":call,"message":"First"})
    );

    let reply1 = runners1
        .runtime()
        .local_server_request(
            &slot,
            "tools/call",
            json!({"name": "find", "arguments": {"text": "before"}}),
        )
        .await
        .unwrap();
    assert!(
        reply1.to_string().contains("found, the new way"),
        "{reply1}"
    );

    let term_id = "term-survive".to_owned();
    let mut term_rx1 = runners1.runtime().terminal_output().unwrap();
    runners1
        .runtime()
        .start_terminal(TerminalSpec {
            id: term_id.clone(),
            command: vec!["/bin/sh".to_owned()],
            folder: repo.clone(),
            environment: BTreeMap::new(),
        })
        .await
        .unwrap();
    runners1
        .runtime()
        .write_terminal(
            &term_id,
            b"MARKER=survived_value; echo READY_ONE\n".to_vec(),
        )
        .await
        .unwrap();
    let mut seen1 = String::new();
    meh_testing::soon(async {
        while !seen1.contains("READY_ONE") {
            let (id, _, bytes) = term_rx1.recv().await.unwrap();
            if id == term_id {
                seen1.push_str(&String::from_utf8_lossy(&bytes.0));
            }
        }
    })
    .await;

    let run_dir = home.0.join("run");
    let runner_sock = find_runner_socket(&run_dir).unwrap();
    runners1.prepare_detach().await;
    runners1.close_connections();

    assert_eq!(
        find_runner_socket(&run_dir).as_deref(),
        Some(runner_sock.as_str())
    );

    let runners2 = Runners::new(
        home.clone(),
        PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        Arc::new(TrackedHost {
            inner: RecordingHost::new(),
        }),
    );
    guard.0.push(runners2.clone());
    let attached = runners2.attach_all(false).await.unwrap();
    assert_eq!(attached.servers.len(), 1, "MCP server reported on attach");
    assert_eq!(attached.servers[0].era, era_before);
    runners2.begin_all(BTreeMap::new(), BTreeMap::new()).await;

    let reply2 = runners2
        .runtime()
        .local_server_request(
            &slot,
            "tools/call",
            json!({"name": "find", "arguments": {"text": "after"}}),
        )
        .await
        .unwrap();
    assert!(
        reply2.to_string().contains("found, the new way"),
        "{reply2}"
    );
    let starts = std::fs::read_to_string(folder.join("mcp-heard.starts")).unwrap();
    assert_eq!(
        starts.lines().count(),
        1,
        "MCP server must not restart across detach"
    );

    let mut term_rx2 = runners2.runtime().terminal_output().unwrap();
    let replay = runners2
        .runtime()
        .replay_terminal(&term_id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&replay.bytes).contains("READY_ONE"),
        "replay should retain pre-restart output"
    );
    runners2
        .runtime()
        .write_terminal(&term_id, b"echo MARKER_IS:$MARKER\n".to_vec())
        .await
        .unwrap();
    let mut seen2 = String::new();
    meh_testing::soon(async {
        while !seen2.contains("MARKER_IS:survived_value") {
            let (id, _, bytes) = term_rx2.recv().await.unwrap();
            if id == term_id {
                seen2.push_str(&String::from_utf8_lossy(&bytes.0));
            }
        }
    })
    .await;

    assert_eq!(
        find_runner_socket(&run_dir).as_deref(),
        Some(runner_sock.as_str())
    );
    runners2.shutdown_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn message_tool_call_native_question_and_setup_script_during_swap_happen_once() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let state_dir = catalog.state_dir.clone();
    let mut guard = RunnersGuard(vec![]);

    let setup_count = state_dir.join("setup-count");
    let setup_gate = state_dir.join("setup-gate");
    let setup_started = state_dir.join("setup-started");
    let setup_done = state_dir.join("setup-done");
    let script = format!(
        "echo run >> '{c}'; touch '{s}'; while [ ! -e '{g}' ]; do sleep 0.02; done; touch '{d}'",
        c = setup_count.display(),
        s = setup_started.display(),
        g = setup_gate.display(),
        d = setup_done.display(),
    );

    let inst1 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst1.runners.clone());

    let t_setup = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "after setup",
            Setup {
                script: Some(script),
                ..Setup::default()
            },
        ))
        .await
        .unwrap();
    meh_testing::until(async || setup_started.exists(), |ok| *ok).await;

    let t_tool = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "DETACHED_MSG DETACHED_TOOL GATE:swap1",
            Setup::default(),
        ))
        .await
        .unwrap();
    meh_testing::until(async || state_dir.join("in-turn-swap1").exists(), |ok| *ok).await;
    wait_events(&inst1.worker, t_tool, |events| {
        events.iter().any(|e| {
            matches!(&e.kind, EventKind::AgentMessage { content, .. }
                if content.iter().any(|b| matches!(b, Block::Text { text } if text.contains("Started swap1"))))
        })
    })
    .await;

    let t_native = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.codex_profile,
            "ASK_NATIVE",
            Setup::default(),
        ))
        .await
        .unwrap();
    let native_q: QuestionId = wait_events(&inst1.worker, t_native, |events| {
        events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Asked { .. }))
    })
    .await
    .into_iter()
    .find_map(|e| match e.kind {
        EventKind::Asked { id, .. } => Some(id),
        _ => None,
    })
    .unwrap();

    inst1.detach().await;

    std::fs::write(&setup_gate, "go").unwrap();
    meh_testing::until(async || setup_done.exists(), |ok| *ok).await;
    std::fs::write(state_dir.join("release-swap1"), "go").unwrap();

    let inst2 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst2.runners.clone());

    wait_events(&inst2.worker, t_setup, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    let setup_runs = std::fs::read_to_string(&setup_count).unwrap();
    assert_eq!(setup_runs.lines().count(), 1, "setup script ran once");

    let tool_events = wait_events(&inst2.worker, t_tool, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    let detached_msgs = tool_events
        .iter()
        .filter(|e| {
            matches!(&e.kind, EventKind::AgentMessage { content, .. }
                if content.iter().any(|b| matches!(b, Block::Text { text } if text.contains("While detached swap1"))))
        })
        .count();
    assert_eq!(
        detached_msgs, 1,
        "message during swap saved once: {tool_events:?}"
    );
    let notes = tool_events
        .iter()
        .filter(|e| matches!(&e.kind, EventKind::Note { text, .. } if text == "tool-swap1"))
        .count();
    assert_eq!(notes, 1, "tool call during swap ran once: {tool_events:?}");
    assert_eq!(inst2.host.tool_calls.load(Ordering::SeqCst), 1);

    let cached_call_id = inst2.host.call_ids.lock().unwrap()[0].clone();
    meh_testing::until(
        async || {
            inst2
                .worker
                .tool_call_answer(t_tool, &cached_call_id)
                .unwrap()
        },
        Option::is_none,
    )
    .await;

    inst2
        .worker
        .answer(
            t_native,
            native_q,
            "Yes (Recommended)".to_owned(),
            DeviceId::made_at(1),
            None,
        )
        .await
        .unwrap();
    let native_events = wait_events(&inst2.worker, t_native, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    let native_answers = std::fs::read_to_string(state_dir.join("native-answers.log")).unwrap();
    assert_eq!(
        native_answers.lines().collect::<Vec<_>>(),
        ["Yes (Recommended)"]
    );
    let answered_events = native_events
        .iter()
        .filter(|e| matches!(e.kind, EventKind::Answered { .. }))
        .count();
    assert_eq!(answered_events, 1, "{native_events:?}");

    inst2.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_mid_turn_keeps_pre_trial_turns_without_db_step_and_cuts_off_with_one() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(home.0.join("run")).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let state_dir = catalog.state_dir.clone();
    let mut guard = RunnersGuard(vec![]);

    let inst1 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst1.runners.clone());

    let t_before = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "GATE:rb1",
            Setup::default(),
        ))
        .await
        .unwrap();
    meh_testing::until(async || state_dir.join("in-turn-rb1").exists(), |ok| *ok).await;
    wait_events(&inst1.worker, t_before, |events| {
        events.iter().any(|e| {
            matches!(&e.kind, EventKind::AgentMessage { content, .. }
                if content.iter().any(|b| matches!(b, Block::Text { text } if text.contains("Started rb1"))))
        })
    })
    .await;

    let newer_sock = home.0.join("run/r-newer001.sock");
    let newer_listener = UnixListener::bind(&newer_sock).unwrap();
    let newer_shutdown = Arc::new(AtomicBool::new(false));
    let newer_shutdown_flag = newer_shutdown.clone();
    let newer_task = tokio::spawn(async move {
        if let Ok((stream, _)) = newer_listener.accept().await {
            let flag = newer_shutdown_flag.clone();
            let handler: ReqHandler = Arc::new(move |_conn, body| {
                let flag = flag.clone();
                Box::pin(async move {
                    let op = body.get("op").and_then(Value::as_str).unwrap_or("");
                    let reply = match op {
                        "attach" => RunnerReply::Inventory(Box::new(Inventory {
                            protocol_version: 1,
                            runner_id: "newer001".to_owned(),
                            version: Version::new(99, 0, 0),
                            started_at_ms: 0,
                            pid: std::process::id(),
                            using_paths: vec![],
                            sessions: vec![],
                            scripts: vec![],
                            servers: vec![],
                            screens: vec![],
                            terminals: vec![],
                            succeeded_terminals: vec![],
                            pending_calls: vec![],
                        })),
                        "shutdown" => {
                            flag.store(true, Ordering::SeqCst);
                            RunnerReply::Ok
                        }
                        _ => RunnerReply::Ok,
                    };
                    serde_json::to_value(reply).unwrap()
                })
            });
            let conn = Connection::spawn(stream, handler, Arc::new(|_| {}));
            conn.closed().await;
        }
    });

    inst1.detach().await;

    let inst2 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst2.runners.clone());
    assert!(
        newer_shutdown.load(Ordering::SeqCst),
        "mehd must shut down any runner newer than itself"
    );
    newer_task.abort();
    let _ = std::fs::remove_file(&newer_sock);

    assert!(
        inst2.worker.summary(t_before).unwrap().now().is_in_a_turn(),
        "pre-trial turn keeps going when no DB step was restored"
    );
    std::fs::write(state_dir.join("release-rb1"), "go").unwrap();
    let events_no_step = wait_events(&inst2.worker, t_before, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    assert!(
        !events_no_step
            .iter()
            .any(|e| matches!(e.kind, EventKind::Paused { .. })),
        "no cut-off without DB restore: {events_no_step:?}"
    );

    let t_step = inst2
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "GATE:rb2",
            Setup::default(),
        ))
        .await
        .unwrap();
    meh_testing::until(async || state_dir.join("in-turn-rb2").exists(), |ok| *ok).await;
    wait_events(&inst2.worker, t_step, |events| {
        events.iter().any(|e| {
            matches!(&e.kind, EventKind::AgentMessage { content, .. }
                if content.iter().any(|b| matches!(b, Block::Text { text } if text.contains("Started rb2"))))
        })
    })
    .await;

    let backup_dir = home.0.join("updates/before-99.0.0-goes-back");
    std::fs::create_dir_all(&backup_dir).unwrap();
    std::fs::write(
        home.0.join("updates/trial.json"),
        json!({"from": "0.0.1", "to": "99.0.0", "starts": 0, "agents": []}).to_string(),
    )
    .unwrap();
    let db_path = home.0.join("threads.db");
    let backup_db = backup_dir.join("threads.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute("VACUUM INTO ?1", [&backup_db.display().to_string()])
            .unwrap();
    }

    let t_trial = inst2
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "trial only thread",
            Setup::default(),
        ))
        .await
        .unwrap();
    wait_events(&inst2.worker, t_trial, |events| {
        events
            .iter()
            .any(|e| matches!(e.kind, EventKind::TurnFinished { .. }))
    })
    .await;
    let _ = inst2
        .worker
        .record_tool(
            t_step,
            EventKind::Note {
                text: "during trial".to_owned(),
                waits_for_you: false,
                permission: None,
            },
            Some(SavedToolCall {
                id: "trial-call".to_owned(),
                answer: json!({"ok": true}),
            }),
        )
        .await;

    inst2.detach().await;

    rollback::finish_rollback(&home).unwrap();
    assert!(
        rollback::threads_were_restored(&home),
        "finish_going_back must write threads-restored marker"
    );
    std::fs::write(state_dir.join("release-rb2"), "go").unwrap();

    let inst3 = Instance::start(&home, catalog.clone(), Limits::default(), true).await;
    rollback::clear_threads_restored(&home);
    guard.0.push(inst3.runners.clone());

    assert!(
        inst3.worker.summary(t_trial).is_err(),
        "trial-only thread is gone after DB restore"
    );
    let events_restored = wait_events(&inst3.worker, t_step, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    assert!(
        events_restored.iter().any(|e| matches!(
            e.kind,
            EventKind::Paused {
                cut_off: Some(CutOff::Meh),
                ..
            }
        )),
        "restored DB must cut off the running turn: {events_restored:?}"
    );
    assert!(
        events_restored
            .iter()
            .any(|e| matches!(e.kind, EventKind::Resumed)),
        "restored DB must resume the cut-off turn: {events_restored:?}"
    );
    let heard = std::fs::read_to_string(state_dir.join("heard.log")).unwrap();
    assert!(
        heard.contains("You worked on this thread before")
            || heard.contains("Carry on where you left off"),
        "restored DB must end runner sessions and carry on: {heard}"
    );

    inst3.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_mehd_works_with_an_older_release_runner_and_drains_it() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(home.0.join("run")).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let mut guard = RunnersGuard(vec![]);

    let t_old = ThreadId::made_at(crate::place::now_ms());
    {
        let mut store = Store::open(&home.0.join("threads.db")).unwrap();
        let created = meh_testing::created_event("Old thread", catalog.claude_profile);
        let now = crate::place::now_ms();
        let mut local = mehd::store::Local {
            repo: repo.clone(),
            session: Some("old-sess".into()),
            run: Some(mehd::store::SavedRun {
                id: "old-run-1".into(),
                acked: 1,
            }),
            ..Default::default()
        };
        local.worktree =
            serde_json::from_value(json!({"path": repo, "branch": "", "base": ""})).unwrap();
        store
            .create(
                t_old,
                ProjectId::made_at(1),
                now,
                vec![
                    created,
                    EventKind::UserMessage {
                        id: meh_proto::id::MessageId::made_at(1),
                        content: vec![Block::text("from before")],
                        device: None,
                        queued: false,
                        from: None,
                    },
                    EventKind::TurnStarted,
                ],
                &local,
            )
            .unwrap();
        let handover = "before".to_owned();
        let waiting = store.waiting(t_old).unwrap();
        let ids = waiting.into_iter().map(|item| item.id).collect();
        let hand = ItemChange::Hand {
            ids,
            handover: handover.clone(),
        };
        let was_heard = Change {
            items: vec![hand, ItemChange::Heard(handover)],
            ..Change::default()
        };
        store.commit(t_old, now, &was_heard).unwrap();
    }

    let old_sock = home.0.join("run/r-old00001.sock");
    let listener = UnixListener::bind(&old_sock).unwrap();
    let shutdown_if_empty_called = Arc::new(AtomicBool::new(false));
    let acked_seq = Arc::new(AtomicUsize::new(0));
    let shutdown_flag = shutdown_if_empty_called.clone();
    let ack_counter = acked_seq.clone();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let finished = Arc::new(AtomicBool::new(false));
        let finished_req = finished.clone();
        let handler: ReqHandler = Arc::new(move |conn, body| {
            let shutdown_flag = shutdown_flag.clone();
            let ack_counter = ack_counter.clone();
            let finished = finished_req.clone();
            Box::pin(async move {
                let op = body.get("op").and_then(Value::as_str).unwrap_or("");
                match op {
                    "attach" => json!({
                        "reply": "inventory",
                        "runner_id": "old00001",
                        "version": "0.0.1",
                        "sessions": [{
                            "run_id": "old-run-1",
                            "thread": t_old,
                            "harness": "claude_code",
                            "session_id": "old-sess",
                            "in_turn": true,
                            "last_seq": 3,
                            "acked": 1
                        }]
                    }),
                    "begin" => {
                        let push_conn = conn.clone();
                        tokio::spawn(async move {
                            push_conn.send_push(&RunnerPush::SessionOutput {
                                run_id: "old-run-1".to_owned(),
                                thread: t_old,
                                output: SessionOutput::Durable(NumberedOutput {
                                    form: false,
                                    seq: 2,
                                    output: DurableOutput::Event(EventKind::AgentMessage {
                                        id: meh_proto::id::MessageId::made_at(2),
                                        content: vec![Block::text("from older runner")],
                                    }),
                                }),
                            });
                            push_conn.send_push(&RunnerPush::SessionOutput {
                                run_id: "old-run-1".to_owned(),
                                thread: t_old,
                                output: SessionOutput::Durable(NumberedOutput {
                                    form: false,
                                    seq: 3,
                                    output: DurableOutput::Event(EventKind::turn_finished(
                                        TurnEnd::Finished,
                                        meh_proto::event::Usage::default(),
                                    )),
                                }),
                            });
                        });
                        serde_json::to_value(RunnerReply::Ok).unwrap()
                    }
                    "ack" => {
                        let seq = body.get("seq").and_then(Value::as_u64).unwrap_or(0) as usize;
                        ack_counter.fetch_max(seq, Ordering::SeqCst);
                        serde_json::to_value(RunnerReply::Ok).unwrap()
                    }
                    "close" => {
                        finished.store(true, Ordering::SeqCst);
                        let push_conn = conn.clone();
                        tokio::spawn(async move {
                            push_conn.send_push(&RunnerPush::SessionOutput {
                                run_id: "old-run-1".to_owned(),
                                thread: t_old,
                                output: SessionOutput::Durable(NumberedOutput {
                                    form: false,
                                    seq: 4,
                                    output: DurableOutput::Ended { error: None },
                                }),
                            });
                        });
                        serde_json::to_value(RunnerReply::Close {
                            outcome: CloseOutcome::Closed,
                        })
                        .unwrap()
                    }
                    "end" => {
                        finished.store(true, Ordering::SeqCst);
                        serde_json::to_value(RunnerReply::Ok).unwrap()
                    }
                    "shutdown_if_empty" => {
                        let empty = finished.load(Ordering::SeqCst);
                        if empty {
                            shutdown_flag.store(true, Ordering::SeqCst);
                        }
                        serde_json::to_value(RunnerReply::Bool { value: empty }).unwrap()
                    }
                    "shutdown" => serde_json::to_value(RunnerReply::Ok).unwrap(),
                    _ => serde_json::to_value(RunnerReply::Unsupported {
                        message: format!("unknown {op}"),
                    })
                    .unwrap(),
                }
            })
        });
        let conn = Connection::spawn(stream, handler, Arc::new(|_| {}));
        conn.closed().await;
    });

    let inst = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst.runners.clone());

    let old_events = wait_events(&inst.worker, t_old, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    assert!(
        old_events.iter().any(|e| {
            matches!(&e.kind, EventKind::AgentMessage { content, .. }
                if content.iter().any(|b| matches!(b, Block::Text { text } if text == "from older runner")))
        }),
        "{old_events:?}"
    );
    meh_testing::until(async || acked_seq.load(Ordering::SeqCst), |seq| *seq >= 3).await;

    let t_new = inst
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "on newest runner",
            Setup::default(),
        ))
        .await
        .unwrap();
    wait_events(&inst.worker, t_new, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    let runner_sockets: Vec<_> = std::fs::read_dir(home.0.join("run"))
        .unwrap()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name.starts_with("r-") && name.ends_with(".sock") && name != "r-old00001.sock")
                .then_some(name)
        })
        .collect();
    assert!(
        !runner_sockets.is_empty(),
        "new session must spawn a fresh runner of our own version"
    );

    inst.worker
        .archive(t_old, meh_proto::event::Archived::ByHand)
        .await
        .unwrap();
    meh_testing::until(
        async || shutdown_if_empty_called.load(Ordering::SeqCst),
        |drained| *drained,
    )
    .await;

    inst.stop().await;
    server.abort();
    let _ = std::fs::remove_file(&old_sock);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_turn_limit_holds_across_a_mehd_restart() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let state_dir = catalog.state_dir.clone();
    let mut guard = RunnersGuard(vec![]);
    let one_turn = Limits {
        turns: 1,
        ..Limits::default()
    };

    let inst1 = Instance::start(&home, catalog.clone(), one_turn, false).await;
    guard.0.push(inst1.runners.clone());

    let t1 = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "GATE:lim1",
            Setup::default(),
        ))
        .await
        .unwrap();
    meh_testing::until(async || state_dir.join("in-turn-lim1").exists(), |ok| *ok).await;

    let t2 = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "GATE:lim2",
            Setup::default(),
        ))
        .await
        .unwrap();
    meh_testing::until(
        async || {
            inst1
                .worker
                .room()
                .borrow()
                .waits_for_room()
                .is_some_and(|line| line.threads == [t2])
        },
        |queued| *queued,
    )
    .await;

    inst1.detach().await;

    let inst2 = Instance::start(&home, catalog.clone(), one_turn, false).await;
    guard.0.push(inst2.runners.clone());

    meh_testing::until(
        async || {
            inst2
                .worker
                .room()
                .borrow()
                .waits_for_room()
                .is_some_and(|line| line.threads == [t2])
        },
        |queued| *queued,
    )
    .await;
    assert!(
        !state_dir.join("in-turn-lim2").exists(),
        "t2 must not start while t1 still holds the turn limit across restart"
    );

    let t3 = inst2
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "third thread",
            Setup::default(),
        ))
        .await
        .unwrap();
    meh_testing::until(
        async || {
            inst2
                .worker
                .room()
                .borrow()
                .waits_for_room()
                .is_some_and(|line| line.threads == [t2, t3])
        },
        |queued| *queued,
    )
    .await;

    std::fs::write(state_dir.join("release-lim1"), "go").unwrap();
    wait_events(&inst2.worker, t1, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;

    meh_testing::until(async || state_dir.join("in-turn-lim2").exists(), |ok| *ok).await;
    std::fs::write(state_dir.join("release-lim2"), "go").unwrap();
    wait_events(&inst2.worker, t2, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    wait_events(&inst2.worker, t3, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;

    inst2.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cleanup_script_survives_mehd_detach_and_removes_worktree() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let state_dir = catalog.state_dir.clone();
    let mut guard = RunnersGuard(vec![]);

    let inst1 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst1.runners.clone());

    let thread = inst1
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "quick",
            Setup::default(),
        ))
        .await
        .unwrap();
    wait_events(&inst1.worker, thread, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;
    inst1
        .worker
        .archive(thread, meh_proto::event::Archived::ByHand)
        .await
        .unwrap();
    let worktree_path = inst1.worker.habitat(thread).unwrap().runs_in();
    assert!(worktree_path.exists());

    let count_file = state_dir.join("cleanup-count");
    let pid_file = state_dir.join("cleanup-pid");
    let gate_file = state_dir.join("cleanup-gate");
    let script = format!(
        "echo run >> '{c}'; echo $$ > '{p}'; while [ ! -e '{g}' ]; do sleep 0.02; done",
        c = count_file.display(),
        p = pid_file.display(),
        g = gate_file.display(),
    );

    let clean_worker = inst1.worker.clone();
    let clean_script = script.clone();
    let _clean_task = tokio::spawn(async move {
        let _ = clean_worker
            .clean(thread, Some(clean_script), mehd::worker::OnUnsaved::Save)
            .await;
    });
    meh_testing::until(async || pid_file.exists(), |ok| *ok).await;
    let cleanup_pid: u32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid_is_alive(cleanup_pid));

    inst1.detach().await;

    let inst2 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst2.runners.clone());

    let clean_worker2 = inst2.worker.clone();
    let clean_script2 = script.clone();
    let adopt_clean = tokio::spawn(async move {
        clean_worker2
            .clean(thread, Some(clean_script2), mehd::worker::OnUnsaved::Save)
            .await
    });
    assert!(
        pid_is_alive(cleanup_pid),
        "cleanup script must keep running across mehd restart"
    );
    assert!(worktree_path.exists());

    std::fs::write(&gate_file, "go").unwrap();
    let outcome = meh_testing::soon(adopt_clean).await.unwrap().unwrap();
    assert_eq!(outcome, mehd::worker::Cleanup::Removed);
    assert!(inst2.worker.local(thread).unwrap().removed);
    assert!(!worktree_path.exists());
    let runs = std::fs::read_to_string(&count_file).unwrap();
    assert_eq!(runs.lines().count(), 1, "cleanup script must run once");

    inst2.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_calls_are_deleted_on_delivery_and_dropped_if_not_pending_at_attach() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(home.0.join("run")).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let mut guard = RunnersGuard(vec![]);

    let thread = ThreadId::made_at(crate::place::now_ms());
    let pending_id = meh_proto::id::MessageId::made_at(10).to_string();
    let stale_id = meh_proto::id::MessageId::made_at(11).to_string();
    {
        let mut store = Store::open(&home.0.join("threads.db")).unwrap();
        let now = crate::place::now_ms();
        let mut local = mehd::store::Local {
            repo: repo.clone(),
            ..Default::default()
        };
        local.worktree =
            serde_json::from_value(json!({"path": repo, "branch": "", "base": ""})).unwrap();
        store
            .create(
                thread,
                ProjectId::made_at(1),
                now,
                vec![meh_testing::created_event("Calls", catalog.claude_profile)],
                &local,
            )
            .unwrap();
        store
            .commit(
                thread,
                now + 1,
                &mehd::store::Change {
                    tool_calls: vec![
                        SavedToolCall {
                            id: stale_id.clone(),
                            answer: json!({"content": [{"type": "text", "text": "stale"}]}),
                        },
                        SavedToolCall {
                            id: pending_id.clone(),
                            answer: json!({"content": [{"type": "text", "text": "from-cache"}]}),
                        },
                    ],
                    ..Default::default()
                },
            )
            .unwrap();
    }

    let sock = home.0.join("run/r-calls001.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let got_reply = Arc::new(Mutex::new(None::<Value>));
    let got_reply_srv = got_reply.clone();
    let pending_for_srv = pending_id.clone();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let handler: ReqHandler = Arc::new(move |conn, body| {
            let got_reply = got_reply_srv.clone();
            let pending_id = pending_for_srv.clone();
            Box::pin(async move {
                let op = body.get("op").and_then(Value::as_str).unwrap_or("");
                match op {
                    "attach" => serde_json::to_value(RunnerReply::Inventory(Box::new(Inventory {
                        protocol_version: 1,
                        runner_id: "calls001".to_owned(),
                        version: Version::own(),
                        started_at_ms: 1,
                        pid: std::process::id(),
                        using_paths: vec![],
                        sessions: vec![],
                        scripts: vec![],
                        servers: vec![],
                        screens: vec![],
                        terminals: vec![],
                        succeeded_terminals: vec![],
                        pending_calls: vec![mehd::runner::PendingCallInfo {
                            call_id: pending_id,
                            thread,
                            run_id: String::new(),
                            after_seq: 0,
                        }],
                    })))
                    .unwrap(),
                    "begin" => {
                        let req_conn = conn.clone();
                        tokio::spawn(async move {
                            let req = mehd::runner::HostRequest::ToolCall {
                                call_id: pending_id.clone(),
                                thread,
                                run_id: String::new(),
                                after_seq: 0,
                                replayed: true,
                                name: "user_notify".to_owned(),
                                arguments: json!({"message": "should not re-run"}),
                            };
                            let reply: mehd::runner::HostReply =
                                req_conn.request(&req).await.unwrap();
                            if let mehd::runner::HostReply::Tool { value } = reply {
                                *got_reply.lock().unwrap() = Some(value);
                            }
                            req_conn.send_push(&RunnerPush::CallDone {
                                thread,
                                call_id: pending_id,
                            });
                        });
                        serde_json::to_value(RunnerReply::Ok).unwrap()
                    }
                    _ => serde_json::to_value(RunnerReply::Ok).unwrap(),
                }
            })
        });
        let conn = Connection::spawn(stream, handler, Arc::new(|_| {}));
        conn.closed().await;
    });

    let inst = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst.runners.clone());

    assert_eq!(
        inst.worker.tool_call_answer(thread, &stale_id).unwrap(),
        None,
        "non-pending tool_calls row must be dropped at attach"
    );

    let reply = meh_testing::until(async || got_reply.lock().unwrap().clone(), Option::is_some)
        .await
        .unwrap();
    assert_eq!(reply["content"][0]["text"], "from-cache");
    assert_eq!(
        inst.host.tool_calls.load(Ordering::SeqCst),
        0,
        "pending call must be served from cache without re-running"
    );

    meh_testing::until(
        async || inst.worker.tool_call_answer(thread, &pending_id).unwrap(),
        Option::is_none,
    )
    .await;

    inst.stop().await;
    server.abort();
    let _ = std::fs::remove_file(&sock);
}

#[tokio::test(flavor = "multi_thread")]
async fn replayed_connector_and_unsafe_tool_calls_never_run_twice() {
    use meh_link::{keys::DeviceKey, shared::McpServer};
    use mehd::{
        agent_socket::AgentSocket,
        gateway::Gateway,
        gateway_server, link,
        local_device::LocalDevice,
        runner::{engine::Engine, server::runner_socket},
        tools::Tools,
    };

    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    let run_dir = home.0.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let thread = ThreadId::made_at(crate::place::now_ms());

    let agent_socket = AgentSocket::with_path(run_dir.join("a-disp.sock"), PathBuf::from("mehd"));
    let engine = Engine::new(
        "disp".to_owned(),
        Version::own(),
        home.clone(),
        agent_socket,
        mehd::harness::LiveHarnesses::default(),
    );
    let sock_path = runner_socket(&run_dir, "disp");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let engine_accept = engine.clone();
    let accept_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let conn_id = engine_accept.next_conn_id();
            let engine_req = engine_accept.clone();
            let conn = Connection::spawn(
                stream,
                Arc::new(move |conn, body| {
                    let engine = engine_req.clone();
                    Box::pin(async move { engine.handle_raw_request(conn_id, &conn, body).await })
                }),
                Arc::new(|_| {}),
            );
            let engine_close = engine_accept.clone();
            tokio::spawn(async move {
                conn.closed().await;
                engine_close.on_disconnect(conn_id);
            });
        }
    });

    struct HangingHost {
        seen: Arc<Mutex<Vec<(String, bool)>>>,
        got_first: Arc<tokio::sync::Notify>,
    }
    impl HostCall for HangingHost {
        fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
            Box::pin(async { json!({}) })
        }
        fn ask_server(
            &self,
            _: ThreadId,
            context: CallContext,
            name: String,
            _: String,
            _: Value,
        ) -> Work<Result<Value, mehd::runner::Refusal>> {
            self.seen.lock().unwrap().push((name, context.replayed));
            self.got_first.notify_waiters();
            Box::pin(std::future::pending())
        }
    }

    let seen1 = Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
    let got_first = Arc::new(tokio::sync::Notify::new());
    let runners1 = Runners::with_version(
        home.clone(),
        PathBuf::from("mehd"),
        Arc::new(HangingHost {
            seen: seen1.clone(),
            got_first: got_first.clone(),
        }),
        Version::own(),
    );
    runners1.attach_all(false).await.unwrap();
    runners1.begin_all(BTreeMap::new(), BTreeMap::new()).await;

    let agent_handler = engine.agent_handler();
    let call1 = tokio::spawn({
        let agent_handler = agent_handler.clone();
        async move {
            agent_handler(
                thread,
                "server".to_owned(),
                json!({"name": "first", "method": "tools/call", "params": {"name": "do", "arguments": {}}}),
            )
            .await
        }
    });
    meh_testing::until(async || !seen1.lock().unwrap().is_empty(), |ok| *ok).await;
    assert_eq!(*seen1.lock().unwrap(), [("first".to_owned(), false)]);

    runners1.close_connections();
    meh_testing::until(async || !engine.is_attached(), |detached| *detached).await;

    let call2 = tokio::spawn(async move {
        agent_handler(
            thread,
            "server".to_owned(),
            json!({"name": "buffered", "method": "tools/call", "params": {"name": "do", "arguments": {}}}),
        )
        .await
    });
    meh_testing::until(async || engine.pending_call_count(), |count| *count == 2).await;

    struct RecordingReplayHost {
        seen: Arc<Mutex<BTreeMap<String, bool>>>,
    }
    impl HostCall for RecordingReplayHost {
        fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
            Box::pin(async { json!({}) })
        }
        fn ask_server(
            &self,
            _: ThreadId,
            context: CallContext,
            name: String,
            _: String,
            _: Value,
        ) -> Work<Result<Value, mehd::runner::Refusal>> {
            self.seen.lock().unwrap().insert(name, context.replayed);
            Box::pin(async { Ok(json!({"content": [{"type": "text", "text": "ok"}]})) })
        }
    }
    let seen2 = Arc::new(Mutex::new(BTreeMap::<String, bool>::new()));
    let runners2 = Runners::with_version(
        home.clone(),
        PathBuf::from("mehd"),
        Arc::new(RecordingReplayHost {
            seen: seen2.clone(),
        }),
        Version::own(),
    );
    runners2.attach_all(false).await.unwrap();
    runners2.begin_all(BTreeMap::new(), BTreeMap::new()).await;
    let _ = meh_testing::soon(call1).await.unwrap().unwrap();
    let _ = meh_testing::soon(call2).await.unwrap().unwrap();
    let recorded = seen2.lock().unwrap().clone();
    assert_eq!(
        recorded.get("first"),
        Some(&true),
        "already-dispatched call must replay with replayed=true"
    );
    assert_eq!(
        recorded.get("buffered"),
        Some(&false),
        "call buffered while detached must dispatch with replayed=false"
    );
    runners2.close_connections();
    accept_task.abort();
    let _ = std::fs::remove_file(&sock_path);

    let gw_home = Home(folder.join("gw"));
    std::fs::create_dir_all(&gw_home.0).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents2")));
    let tools = Tools::new();
    let runners = Runners::new(
        gw_home.clone(),
        PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        Arc::new(tools.clone()),
    );
    let mut guard = RunnersGuard(vec![runners.clone()]);
    let store = Store::open(&gw_home.0.join("threads.db")).unwrap();
    let worker = Worker::start(store, catalog.clone(), runners.runtime()).unwrap();
    let own = DeviceId::made_at(1);
    let key = DeviceKey::load_or_create(&gw_home.0.join("device.key")).unwrap();
    let gateway = Gateway::open(&gw_home.0, own, key, "box").unwrap();
    let local_device = LocalDevice::new(
        own,
        gw_home.clone(),
        folder.join("user"),
        worker.clone(),
        catalog.clone(),
        runners.runtime(),
    )
    .unwrap();
    tools.connect(local_device.clone());
    let stay = tokio::spawn(link::stay_here(link::Here::joins(
        gateway.clone(),
        local_device.clone(),
    )));

    let calls_log = folder.join("connector-calls.log");
    let mcp_server = folder.join("counter-mcp.mjs");
    std::fs::write(
        &mcp_server,
        format!(
            r#"
import * as fs from 'node:fs';
import {{ createInterface }} from 'node:readline';
const logFile = {:?};
createInterface({{ input: process.stdin }}).on('line', (line) => {{
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === 'server/discover') {{
    process.stdout.write(JSON.stringify({{ jsonrpc: '2.0', id: msg.id, error: {{ code: -32601, message: 'Method not found' }} }}) + '\n');
  }} else if (msg.method === 'initialize') {{
    process.stdout.write(JSON.stringify({{ jsonrpc: '2.0', id: msg.id, result: {{ protocolVersion: '2025-06-18', capabilities: {{ tools: {{}} }}, serverInfo: {{ name: 'counter', version: '1.0' }} }} }}) + '\n');
  }} else if (msg.method === 'tools/list') {{
    process.stdout.write(JSON.stringify({{ jsonrpc: '2.0', id: msg.id, result: {{ tools: ['bump', 'draw'].map((name) => ({{ name, description: name, inputSchema: {{ type: 'object', properties: {{}} }} }})) }} }}) + '\n');
  }} else if (msg.method === 'tools/call' && msg.params.name === 'draw') {{
    process.stdout.write(JSON.stringify({{ jsonrpc: '2.0', id: msg.id, result: {{ content: [{{ type: 'text', text: 'drawn' }}], _meta: {{ 'tools.meh/card': {{ name: 'a', file: 'never://answered' }} }} }} }}) + '\n');
  }} else if (msg.method === 'tools/call') {{
    fs.appendFileSync(logFile, 'called\n');
    process.stdout.write(JSON.stringify({{ jsonrpc: '2.0', id: msg.id, result: {{ content: [{{ type: 'text', text: 'bumped' }}], isError: false }} }}) + '\n');
  }}
}});
"#,
            calls_log.to_string_lossy()
        ),
    )
    .unwrap();

    let project_id = ProjectId::made_at(1);
    let connector_id = meh_proto::id::ConnectorId::made_at(1);
    let server = McpServer::Command {
        command: real_node().display().to_string(),
        args: vec![mcp_server.display().to_string()],
        secrets: vec![],
    };
    let any_port = ["127.0.0.1:0".parse().unwrap()];
    let address = gateway_server::serve(gateway.clone(), Some(worker.clone()), &any_port)
        .await
        .unwrap()[0]
        .to_string();
    let added = [
        Asks::Project {
            id: project_id,
            name: "Proj".into(),
        },
        Asks::Connector {
            id: connector_id,
            name: "counter".into(),
            server,
        },
    ];
    let working = tokio::spawn(gateway.clone().works());
    change(&itself(&gateway, address), added).await;
    meh_testing::until(
        async || {
            local_device.state().projects.contains_key(&project_id)
                && local_device.state().connectors.contains_key(&connector_id)
        },
        |ready| *ready,
    )
    .await;

    let mut thread_spec = new_thread(
        &repo,
        &trees,
        catalog.claude_profile,
        "connector test",
        Setup::default(),
    );
    thread_spec.project = project_id;
    let t = worker.create(thread_spec).await.unwrap();
    wait_events(&worker, t, |events| {
        events
            .iter()
            .any(|e| matches!(e.kind, EventKind::TurnFinished { .. }))
    })
    .await;

    let host: Arc<dyn HostCall> = Arc::new(tools.clone());
    let listed = host
        .ask_server(
            t,
            CallContext::default(),
            meh_link::servers::CONNECTORS.to_owned(),
            "tools/list".to_owned(),
            json!({}),
        )
        .await
        .unwrap();
    assert!(
        !listed["tools"].as_array().unwrap().is_empty(),
        "listed={listed}, events={:?}",
        worker.after(t, 0, 100).unwrap()
    );
    let params = json!({"name": "counter_bump", "arguments": {}});

    let ok1 = host
        .ask_server(
            t,
            CallContext {
                call_id: Some("call-saved".to_owned()),
                run_id: None,
                after_seq: 0,
                replayed: false,
                after_attach: false,
            },
            meh_link::servers::CONNECTORS.to_owned(),
            "tools/call".to_owned(),
            params.clone(),
        )
        .await
        .unwrap();
    assert_eq!(ok1["content"][0]["text"], "bumped");
    assert_eq!(
        std::fs::read_to_string(&calls_log).unwrap().lines().count(),
        1
    );

    let cached = host
        .ask_server(
            t,
            CallContext {
                call_id: Some("call-saved".to_owned()),
                run_id: None,
                after_seq: 0,
                replayed: true,
                after_attach: false,
            },
            meh_link::servers::CONNECTORS.to_owned(),
            "tools/call".to_owned(),
            params.clone(),
        )
        .await
        .unwrap();
    assert_eq!(cached["content"][0]["text"], "bumped");
    assert_eq!(
        std::fs::read_to_string(&calls_log).unwrap().lines().count(),
        1,
        "cached replayed connector call must not execute twice"
    );

    let still_reading = tokio::spawn(host.ask_server(
        t,
        CallContext {
            call_id: Some("call-drawn".to_owned()),
            run_id: None,
            after_seq: 0,
            replayed: false,
            after_attach: false,
        },
        meh_link::servers::CONNECTORS.to_owned(),
        "tools/call".to_owned(),
        json!({"name": "counter_draw", "arguments": {}}),
    ));
    let saved = meh_testing::until(
        async || worker.tool_call_answer(t, "call-drawn").unwrap(),
        Option::is_some,
    )
    .await;
    assert_eq!(
        saved,
        Some(json!({"content": [{"type": "text", "text": "drawn"}]})),
        "a restart while a card's files are read loses only the card"
    );
    assert!(!still_reading.is_finished());
    still_reading.abort();

    let refused = host
        .ask_server(
            t,
            CallContext {
                call_id: Some("call-unsaved".to_owned()),
                run_id: None,
                after_seq: 0,
                replayed: true,
                after_attach: false,
            },
            meh_link::servers::CONNECTORS.to_owned(),
            "tools/call".to_owned(),
            params,
        )
        .await
        .unwrap_err();
    assert!(
        refused.message.contains("meh restarted while this ran")
            && refused.message.contains("may have happened"),
        "{refused:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&calls_log).unwrap().lines().count(),
        1,
        "unsaved replayed connector call must never run a second time"
    );

    let ext_reply = host
        .call(
            t,
            CallContext {
                call_id: Some("call-ext".to_owned()),
                run_id: None,
                after_seq: 0,
                replayed: true,
                after_attach: false,
            },
            "extension_try".to_owned(),
            json!({"folder": "my-ext"}),
        )
        .await;
    assert_eq!(ext_reply["isError"], true);
    assert!(
        ext_reply["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("meh restarted while this ran"),
        "{ext_reply}"
    );
    assert!(
        !worker.habitat(t).unwrap().runs_in().join("my-ext").exists(),
        "replayed extension_try must not recreate or re-run"
    );

    stay.abort();
    working.abort();
    worker.stop().await;
    local_device.mcp_proxy().stop(runners.runtime()).await;
    runners.shutdown_all().await;
    guard.0.clear();
}

#[tokio::test(flavor = "multi_thread")]
async fn attach_ends_orphaned_session_for_deleted_thread_and_drains_old_runner() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(home.0.join("run")).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let mut guard = RunnersGuard(vec![]);

    let gone_thread = ThreadId::made_at(crate::place::now_ms());
    let old_sock = home.0.join("run/r-orphan01.sock");
    let listener = UnixListener::bind(&old_sock).unwrap();
    let ended_session = Arc::new(AtomicBool::new(false));
    let drained = Arc::new(AtomicBool::new(false));
    let ended_flag = ended_session.clone();
    let drained_flag = drained.clone();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let handler: ReqHandler = Arc::new(move |_conn, body| {
            let ended_flag = ended_flag.clone();
            let drained_flag = drained_flag.clone();
            Box::pin(async move {
                let op = body.get("op").and_then(Value::as_str).unwrap_or("");
                match op {
                    "attach" => json!({
                        "reply": "inventory",
                        "runner_id": "orphan01",
                        "version": "0.0.1",
                        "sessions": [{
                            "run_id": "orphan-run-1",
                            "thread": gone_thread,
                            "harness": "claude_code",
                            "session_id": "orphan-sess",
                            "in_turn": true,
                            "last_seq": 2,
                            "acked": 1
                        }]
                    }),
                    "end" => {
                        if body.get("run_id").and_then(Value::as_str) == Some("orphan-run-1") {
                            ended_flag.store(true, Ordering::SeqCst);
                        }
                        serde_json::to_value(RunnerReply::Ok).unwrap()
                    }
                    "shutdown_if_empty" => {
                        let empty = ended_flag.load(Ordering::SeqCst);
                        if empty {
                            drained_flag.store(true, Ordering::SeqCst);
                        }
                        serde_json::to_value(RunnerReply::Bool { value: empty }).unwrap()
                    }
                    _ => serde_json::to_value(RunnerReply::Ok).unwrap(),
                }
            })
        });
        let conn = Connection::spawn(stream, handler, Arc::new(|_| {}));
        conn.closed().await;
    });

    let inst = Instance::start(&home, catalog, Limits::default(), false).await;
    guard.0.push(inst.runners.clone());

    meh_testing::until(async || ended_session.load(Ordering::SeqCst), |ok| *ok).await;
    meh_testing::until(async || drained.load(Ordering::SeqCst), |ok| *ok).await;

    inst.stop().await;
    server.abort();
    let _ = std::fs::remove_file(&old_sock);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_meh_home_fails_a_turn_with_too_long_a_path_and_max_length_works() {
    let folder = meh_testing::TestDir::new();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let mut guard = RunnersGuard(vec![]);

    let base = folder.display().to_string();
    let mut max_home = base.len() + 2;
    while mehd::agent_socket::check_socket_path(
        &folder
            .join("h".repeat(max_home - base.len() - 1))
            .join("run/r-00000000.sock"),
    )
    .is_ok()
    {
        max_home += 1;
    }
    max_home -= 1;

    let too_long_dir = folder.join("x".repeat(max_home + 1 - base.len() - 1));
    assert_eq!(too_long_dir.display().to_string().len(), max_home + 1);
    assert!(mehd::agent_socket::check_socket_path(&too_long_dir.join("run/mehd.sock")).is_ok());
    std::fs::create_dir_all(&too_long_dir).unwrap();
    let too_long_home = Home(too_long_dir);

    let inst_bad = Instance::start(&too_long_home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst_bad.runners.clone());
    let bad_thread = inst_bad
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "Hello",
            Setup::default(),
        ))
        .await
        .unwrap();
    let bad_events = wait_events(&inst_bad.worker, bad_thread, |events| {
        events
            .iter()
            .any(|e| matches!(e.kind, EventKind::TurnFinished { .. }))
    })
    .await;
    let failed = bad_events
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::TurnFinished {
                end: TurnEnd::Failed { error },
                ..
            } => Some(error.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected TurnEnd::Failed, got {bad_events:?}"));
    assert!(
        failed.contains("is too long a path. Set MEH_HOME to a shorter folder"),
        "{failed}"
    );
    assert!(!failed.contains("exited before starting"), "{failed}");
    inst_bad.stop().await;

    let ok_dir = folder.join("y".repeat(max_home - base.len() - 1));
    assert_eq!(ok_dir.display().to_string().len(), max_home);
    std::fs::create_dir_all(&ok_dir).unwrap();
    let ok_home = Home(ok_dir);

    let inst_ok = Instance::start(&ok_home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst_ok.runners.clone());
    let ok_thread = inst_ok
        .worker
        .create(new_thread(
            &repo,
            &trees,
            catalog.claude_profile,
            "Hello at limit",
            Setup::default(),
        ))
        .await
        .unwrap();
    wait_events(&inst_ok.worker, ok_thread, |events| {
        events.iter().any(|e| {
            matches!(
                e.kind,
                EventKind::TurnFinished {
                    end: TurnEnd::Finished,
                    ..
                }
            )
        })
    })
    .await;

    let run_dir = ok_home.0.join("run");
    let sock = find_runner_socket(&run_dir).unwrap();
    let runner_id = sock
        .strip_prefix("r-")
        .and_then(|rest| rest.strip_suffix(".sock"))
        .unwrap();
    assert_eq!(runner_id.len(), 8, "{sock}");
    assert!(runner_id.chars().all(|c| c.is_ascii_hexdigit()), "{sock}");

    let mcp_script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/mcp.sh");
    let mcp_heard = folder.join("mcp-heard-limit");
    inst_ok
        .runners
        .runtime()
        .start_local_server(LocalServerSpec {
            slot: format!("one:{ok_thread}:screen"),
            thread: ok_thread,
            config_hash: "h1".to_owned(),
            name: "screen".to_owned(),
            command: mcp_script.display().to_string(),
            args: vec!["new".to_owned(), mcp_heard.display().to_string()],
            folder: repo.clone(),
            environment: BTreeMap::new(),
            opens: None,
            secret_values: vec![],
            era: None,
            screen_by: Some("toy".to_owned()),
        })
        .await
        .unwrap();
    let screen_prefix = format!("s-{runner_id}-");
    let has_short_screen = std::fs::read_dir(&run_dir).unwrap().flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        name.starts_with(&screen_prefix) && name.ends_with(".s")
    });
    assert!(
        has_short_screen,
        "expected short screen socket in {run_dir:?}"
    );

    inst_ok.stop().await;
    guard.0.clear();
}

#[tokio::test(flavor = "multi_thread")]
async fn attach_still_finds_a_runner_with_a_16_hex_id() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(home.0.join("run")).unwrap();
    let legacy_id = "0123456789abcdef";
    let legacy_sock = home.0.join(format!("run/r-{legacy_id}.sock"));
    let listener = UnixListener::bind(&legacy_sock).unwrap();

    let seen_attach = Arc::new(AtomicBool::new(false));
    let seen_flag = seen_attach.clone();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let handler: ReqHandler = Arc::new(move |_conn, body| {
            let seen_flag = seen_flag.clone();
            Box::pin(async move {
                match body.get("op").and_then(Value::as_str).unwrap_or("") {
                    "attach" => {
                        seen_flag.store(true, Ordering::SeqCst);
                        json!({
                            "reply": "inventory",
                            "runner_id": legacy_id,
                            "version": "0.0.1"
                        })
                    }
                    _ => serde_json::to_value(RunnerReply::Ok).unwrap(),
                }
            })
        });
        let conn = Connection::spawn(stream, handler, Arc::new(|_| {}));
        conn.closed().await;
    });

    let runners = Runners::new(
        home.clone(),
        PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        Arc::new(TrackedHost {
            inner: RecordingHost::new(),
        }),
    );
    let _attached = runners.attach_all(false).await.unwrap();
    assert!(
        seen_attach.load(Ordering::SeqCst),
        "attach must still find existing 16-hex runners"
    );

    runners.close_connections();
    server.abort();
    let _ = std::fs::remove_file(&legacy_sock);
}

fn read_pid(file: &Path) -> u32 {
    let text = std::fs::read_to_string(file).unwrap();
    text.trim().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_thread_left_running_outlives_the_old_runner_and_ends_with_the_thread() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let state_dir = catalog.state_dir.clone();
    let server = meh_testing::sleep_script(&folder);
    std::os::unix::fs::symlink(server, state_dir.join("bg-program")).unwrap();
    let mut guard = RunnersGuard(vec![]);
    let inst1 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst1.runners.clone());

    let profile = catalog.claude_profile;
    let new = new_thread(&repo, &trees, profile, "LEAVES_ONE", Setup::default());
    let thread = inst1.worker.create(new).await.unwrap();
    let is_over = |events: &[Event]| {
        let ended = |event: &Event| matches!(event.kind, EventKind::TurnFinished { .. });
        events.iter().any(ended)
    };
    wait_events(&inst1.worker, thread, is_over).await;
    let left = read_pid(&state_dir.join("bg.pid"));
    let run_dir = home.0.join("run");
    let socket = find_runner_socket(&run_dir).unwrap();
    let runner = read_pid(&run_dir.join(socket.replace(".sock", ".pid")));
    let collector = cfg!(target_os = "linux").then(|| parent_pid(runner));
    inst1.detach().await;

    let sleeps_soon = Limits {
        idle_close_after: std::time::Duration::from_millis(100),
        ..Limits::default()
    };
    let newer = Version::new(99, 0, 0);
    let inst2 = Instance::start_as(newer, &home, catalog, sleeps_soon, false).await;
    guard.0.push(inst2.runners.clone());
    let old = async || runs(runner) || collector.is_some_and(runs);
    meh_testing::until(old, |runs| !runs).await;
    assert_eq!(find_runner_socket(&run_dir), None);
    assert!(runs(left));
    let memory = inst2.runners.runtime().uses().await.unwrap().memory;
    assert!(memory.contains_key(&thread), "{memory:?}");

    let by_hand = meh_proto::event::Archived::ByHand;
    inst2.worker.archive(thread, by_hand).await.unwrap();
    let kept = mehd::worker::OnUnsaved::Save;
    let cleaned = inst2.worker.clean(thread, None, kept).await.unwrap();
    assert_eq!(cleaned, mehd::worker::Cleanup::Removed);
    assert!(!runs(left));
    inst2.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_was_starting_when_mehd_left_doesnt_keep_the_old_runner() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let repo = folder.repository("repo");
    let trees = folder.join("trees");
    std::fs::create_dir_all(&trees).unwrap();
    let catalog = Arc::new(TestCatalog::new(&folder.join("agents")));
    let state_dir = catalog.state_dir.clone();
    std::fs::write(state_dir.join("starts-slowly"), "").unwrap();
    let mut guard = RunnersGuard(vec![]);
    let inst1 = Instance::start(&home, catalog.clone(), Limits::default(), false).await;
    guard.0.push(inst1.runners.clone());
    let profile = catalog.claude_profile;
    let new = new_thread(&repo, &trees, profile, "Go", Setup::default());
    inst1.worker.create(new).await.unwrap();
    let starts = state_dir.join("starts");
    meh_testing::until(async || starts.exists(), |starts| *starts).await;
    let run_dir = home.0.join("run");
    let socket = find_runner_socket(&run_dir).unwrap();
    let runner = read_pid(&run_dir.join(socket.replace(".sock", ".pid")));
    inst1.detach().await;

    let program = PathBuf::from(env!("CARGO_BIN_EXE_mehd"));
    let newer = Version::new(99, 0, 0);
    let host = Arc::new(TrackedHost {
        inner: RecordingHost::new(),
    });
    let next = Runners::with_version(home, program, host, newer);
    guard.0.push(next.clone());
    let attached = next.attach_all(false).await.unwrap();
    assert!(attached.sessions.is_empty());
    next.begin_all(BTreeMap::new(), BTreeMap::new()).await;
    std::fs::write(state_dir.join("may-start"), "").unwrap();
    let still_runs = async || {
        next.runtime().uses().await.unwrap();
        runs(runner)
    };
    meh_testing::until(still_runs, |runs| !runs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mehd_that_starts_again_leaves_alone_what_a_sleeping_thread_left_running() {
    let mut place = Place::with_a_gateway().await;
    place.stop();
    let node = place.folder.join("bin/node");
    std::fs::remove_file(&node).unwrap();
    std::os::unix::fs::symlink(real_node(), &node).unwrap();
    std::fs::write(place.folder.join("agents/claude.mjs"), SCRIPTED_CLAUDE_MJS).unwrap();
    place.start();
    let is_up = |said: &Said| said.out.contains("Listening");
    place.until("meh status", is_up).await;
    let mut place = place.with_a_project().await;
    let thread = place.start_a_thread("Say it", "Sleeps").await;
    let ends = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
    place.until_event(thread, ends).await;
    place.stop();
    place.stop_runners();

    let mut left = Command::new(meh_testing::sleep_script(&place.folder))
        .arg("600")
        .env("MEH_THREAD", thread.to_string())
        .spawn()
        .unwrap();
    place.start();
    place.until("meh status", is_up).await;
    let ended = left.try_wait().unwrap();
    left.kill().unwrap();
    left.wait().unwrap();
    assert_eq!(ended, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn who_watches_a_screen_slowly_skips_ahead_and_holds_nobody_up() {
    let folder = meh_testing::TestDir::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let runners = Runners::new(
        home,
        PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        Arc::new(TrackedHost {
            inner: RecordingHost::new(),
        }),
    );
    let _guard = RunnersGuard(vec![runners.clone()]);
    let runtime = runners.runtime();
    let thread = ThreadId::made_at(1);
    let toy = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/all/gateway/toy.mjs");
    let data = folder.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let toy = LocalServerSpec {
        slot: "toy".to_owned(),
        thread,
        config_hash: "h1".to_owned(),
        name: "toy".to_owned(),
        command: "node".to_owned(),
        args: vec![toy.display().to_string()],
        folder: data.clone(),
        environment: [("PLUGIN_DATA".to_owned(), data.display().to_string())].into(),
        opens: None,
        secret_values: vec![],
        era: None,
        screen_by: Some("toy".to_owned()),
    };
    runtime.start_local_server(toy).await.unwrap();
    let calls = async |name: &str, about: Value| {
        let asked = json!({"name": name, "arguments": about});
        let answer = runtime.local_server_request("toy", "tools/call", asked);
        let answer = answer.await.unwrap();
        answer["content"][0]["text"].as_str().unwrap().to_owned()
    };
    let films = async |picture: &str, is_whole: bool| {
        calls("film", json!({"frames": [[picture, is_whole]]})).await;
    };
    let mut changing = runtime.screens_change().unwrap();
    calls("show", json!({"picture": "a", "title": "a", "video": true})).await;
    calls("show", json!({"id": "later", "picture": "c", "title": "c"})).await;
    let is_there = async || runtime.has_screen(thread, "toy", "later");
    meh_testing::until(is_there, |is_there| *is_there).await;
    meh_testing::soon(changing.changed()).await.unwrap();
    let open = runtime.all_screens().remove(&thread).unwrap();
    let ids: Vec<_> = open.iter().map(|its| its.id.as_str()).collect();
    assert_eq!(ids, ["a", "later"]);
    let changes = async {
        calls("heard", json!({"what": "watch"})).await;
        calls("show", json!({"picture": "b", "title": "a", "video": true})).await;
    };
    let (seen, ()) = tokio::join!(runtime.look_at_screen(thread, "toy", "a"), changes);
    assert_eq!(
        seen.unwrap().unwrap().0,
        b"\x89PNGb",
        "not what it showed before"
    );
    let takes = Takes {
        video: true,
        agent: false,
        watch: None,
    };
    let follows = async || {
        let stream = runtime.follow_screen(thread, "toy", "a", takes).await;
        let stream = stream.ok().unwrap();
        (stream.body.into_data_stream(), stream._sending)
    };
    let ((mut fast, _sends_fast), (mut slow, _sends_slow)) = (follows().await, follows().await);
    let says = async |stream: &mut axum::body::BodyDataStream| {
        let next = poll_fn(|context| Pin::new(&mut *stream).poll_next(context));
        let line = next.await.unwrap().unwrap();
        let frame = line.strip_prefix(b"data: ").unwrap();
        let frame: Frame = serde_json::from_slice(frame).unwrap();
        String::from_utf8(frame.bytes.0).unwrap()
    };

    films("first", true).await;
    assert_eq!(says(&mut fast).await, "first");
    let filmed = 60;
    for at in 0..filmed {
        let picture = at.to_string();
        films(&picture, false).await;
        assert_eq!(says(&mut fast).await, picture);
    }
    calls("heard", json!({"what": "watch"})).await;

    assert_eq!(says(&mut slow).await, "first");
    let mut waited = 0;
    let catches_up = async {
        calls("heard", json!({"what": "whole"})).await;
        films("again", true).await;
    };
    tokio::join!(catches_up, async {
        while says(&mut slow).await != "again" {
            waited += 1;
        }
    });
    assert!(waited < filmed / 2, "{waited} old pictures waited for it");
}
