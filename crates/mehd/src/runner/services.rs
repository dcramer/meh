use super::wire::{
    LocalServerSpec, ScreenInventory, ServerInventory, TerminalInventory, TerminalSpec,
};
use crate::{
    agent_socket::bind_unix,
    terminal::{Replay, Start as TerminalStart, Terminals},
};
use axum::body::Bytes as Raw;
use meh_daemon_common::mcp::{self, Era, Hidden, Place, Refusal, Run, Words};
use meh_link::{
    api::{Drew, InTurn, Input, Open, Said, Takes},
    pairing::Bytes,
};
use meh_proto::id::ThreadId;
use meh_screens::host::{
    Listening, SCREEN, ScreenChange, Screens, Sending, UsedReport, WorksReport,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::mpsc;

pub type TerminalOutputCallback = Arc<dyn Fn(String, u64, Bytes) + Send + Sync>;
pub type TerminalSucceededCallback = Arc<dyn Fn(String) + Send + Sync>;
pub type ToolsChangedCallback = Arc<dyn Fn(String) + Send + Sync>;
pub type ServerClosedCallback = Arc<dyn Fn(String) + Send + Sync>;

struct ManagedServer {
    slot: String,
    thread: ThreadId,
    config_hash: String,
    client: mcp::Client,
    _screen: Option<Listening>,
    has_screen: bool,
}

struct ActiveRequestGuard<'a>(&'a AtomicUsize);

impl Drop for ActiveRequestGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct LocalServices {
    servers: Mutex<HashMap<String, Arc<ManagedServer>>>,
    screens: Arc<Screens>,
    terminals: Arc<Terminals>,
    active_requests: AtomicUsize,
    on_tools_changed: Option<ToolsChangedCallback>,
    on_server_closed: Option<ServerClosedCallback>,
}

#[derive(Default)]
pub struct ServiceCallbacks {
    pub on_screen_change: Option<ScreenChange>,
    pub on_works: Option<WorksReport>,
    pub on_used: Option<UsedReport>,
    pub on_terminal_output: Option<TerminalOutputCallback>,
    pub on_terminal_succeeded: Option<TerminalSucceededCallback>,
    pub on_tools_changed: Option<ToolsChangedCallback>,
    pub on_server_closed: Option<ServerClosedCallback>,
}

impl LocalServices {
    pub fn new(run_dir: PathBuf, screen_prefix: String, callbacks: ServiceCallbacks) -> Arc<Self> {
        let ServiceCallbacks {
            on_screen_change,
            on_works,
            on_used,
            on_terminal_output,
            on_terminal_succeeded,
            on_tools_changed,
            on_server_closed,
        } = callbacks;
        let screens = Arc::new(Screens::new(
            run_dir,
            screen_prefix,
            bind_unix,
            on_screen_change,
            on_works,
            on_used,
        ));
        let terminals_slot: Arc<Mutex<Option<Arc<Terminals>>>> = Arc::default();
        let terminals_slot_cb = terminals_slot.clone();
        let terminals = Arc::new(Terminals::new(move |id, at, bytes| {
            if bytes.is_empty()
                && let Some(on_ok) = &on_terminal_succeeded
                && let Some(terminals) = terminals_slot_cb.lock().unwrap().as_ref()
                && terminals.has_succeeded(id)
            {
                on_ok(id.to_owned());
            }
            if let Some(on_out) = &on_terminal_output {
                on_out(id.to_owned(), at, Bytes(bytes.to_vec()));
            }
        }));
        *terminals_slot.lock().unwrap() = Some(terminals.clone());
        Arc::new(Self {
            servers: Mutex::default(),
            screens,
            terminals,
            active_requests: AtomicUsize::new(0),
            on_tools_changed,
            on_server_closed,
        })
    }

    pub async fn start_local_server(
        &self,
        spec: LocalServerSpec,
    ) -> Result<(String, Value), Refusal> {
        let previous = self.servers.lock().unwrap().remove(&spec.slot);
        if let Some(previous) = previous {
            previous.client.end().await;
        }
        let hidden = Hidden::new(spec.secret_values.iter(), None);
        let on_tools_changed = self.on_tools_changed.clone().map(|cb| {
            let slot = spec.slot.clone();
            Arc::new(move || cb(slot.clone())) as Arc<dyn Fn() + Send + Sync>
        });
        let on_closed = self.on_server_closed.clone().map(|cb| {
            let slot = spec.slot.clone();
            Arc::new(move || cb(slot.clone())) as Arc<dyn Fn() + Send + Sync>
        });
        let run = Run {
            words: Words::without(hidden.clone()),
            on_tools_changed,
            on_closed,
            ..Run::default()
        };
        let mut environment = spec.environment;
        let screen = match &spec.screen_by {
            Some(by) => {
                let listening = self
                    .screens
                    .listen(spec.thread, by)
                    .map_err(|error| Refusal::from(hidden.out_of(&error.to_string())))?;
                environment.insert(SCREEN.to_owned(), listening.at.display().to_string());
                Some(listening)
            }
            None => None,
        };
        let start = mcp::Start {
            name: spec.name,
            command: spec.command,
            args: spec.args,
            folder: spec.folder,
            environment,
            opens: spec.opens,
            run,
        };
        let known_era = spec.era.as_deref().and_then(parse_era);
        let client = mcp::Client::connect(&Place::Program(start), hidden, known_era).await?;
        let era = format_era(client.era()).to_owned();
        let hello = client.hello().clone();
        let has_screen = screen.is_some();
        let managed = Arc::new(ManagedServer {
            slot: spec.slot.clone(),
            thread: spec.thread,
            config_hash: spec.config_hash,
            client,
            _screen: screen,
            has_screen,
        });
        self.servers.lock().unwrap().insert(spec.slot, managed);
        Ok((era, hello))
    }

    pub async fn local_server_request(
        &self,
        slot: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, Refusal> {
        self.local_server_request_with(slot, method, params, |_| mcp::Elicitation::default())
            .await
    }

    pub(super) async fn local_server_request_with(
        &self,
        slot: &str,
        method: &str,
        params: Value,
        elicitation: impl FnOnce(ThreadId) -> mcp::Elicitation,
    ) -> Result<Value, Refusal> {
        let server = self
            .servers
            .lock()
            .unwrap()
            .get(slot)
            .cloned()
            .ok_or_else(|| Refusal::from("server isn't running"))?;
        self.active_requests.fetch_add(1, Ordering::SeqCst);
        let _guard = ActiveRequestGuard(&self.active_requests);
        server
            .client
            .request_with(method, params, elicitation(server.thread))
            .await
    }

    pub async fn local_server_list_tools(&self, slot: &str) -> Result<Vec<Value>, Refusal> {
        let server = self
            .servers
            .lock()
            .unwrap()
            .get(slot)
            .cloned()
            .ok_or_else(|| Refusal::from("server isn't running"))?;
        self.active_requests.fetch_add(1, Ordering::SeqCst);
        let _guard = ActiveRequestGuard(&self.active_requests);
        let listed = server.client.list_tools().await?;
        Ok(listed.tools)
    }

    pub fn local_server_is_closed(&self, slot: &str) -> bool {
        self.servers
            .lock()
            .unwrap()
            .get(slot)
            .is_none_or(|server| server.client.is_closed())
    }

    pub fn local_server_tools_changed(&self, slot: &str) -> bool {
        self.servers
            .lock()
            .unwrap()
            .get(slot)
            .is_some_and(|server| server.client.tools_changed())
    }

    pub async fn stop_local_server(&self, slot: &str) {
        let server = self.servers.lock().unwrap().remove(slot);
        if let Some(server) = server {
            server.client.end().await;
        }
    }

    pub async fn stop_thread_servers(&self, thread: ThreadId) {
        let removed: Vec<Arc<ManagedServer>> = {
            let mut servers = self.servers.lock().unwrap();
            let slots: Vec<String> = servers
                .iter()
                .filter(|(_, s)| s.thread == thread)
                .map(|(k, _)| k.clone())
                .collect();
            slots
                .into_iter()
                .filter_map(|slot| servers.remove(&slot))
                .collect()
        };
        for server in removed {
            server.client.end().await;
        }
    }

    pub async fn see_screens(&self, thread: ThreadId, after: u64) -> Open {
        self.screens.open(thread, after).await
    }

    pub fn has_screen(&self, thread: ThreadId, by: &str, id: &str) -> bool {
        self.screens.has(thread, by, id)
    }

    pub fn follow_screen(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
        takes: Takes,
    ) -> Result<(mpsc::Receiver<Raw>, Sending), String> {
        self.screens.follow(thread, by, id, takes)
    }

    pub fn drew_screen(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
        drew: Drew,
    ) -> Result<(), String> {
        self.screens.drew(thread, by, id, drew)
    }

    pub async fn look_at_screen(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
    ) -> Result<Option<Bytes>, String> {
        self.screens.looks(thread, by, id).await
    }

    pub async fn use_screen(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
        inputs: Vec<Input>,
        in_turn: Option<InTurn>,
    ) -> Result<Option<Said>, String> {
        self.screens.uses(thread, by, id, inputs, in_turn).await
    }

    pub fn start_terminal(&self, spec: &TerminalSpec) -> Result<(), String> {
        self.terminals.start(
            &spec.id,
            &TerminalStart {
                command: &spec.command,
                folder: &spec.folder,
                environment: &spec.environment,
            },
        )
    }

    pub fn is_terminal_open(&self, id: &str) -> bool {
        self.terminals.is_open(id)
    }

    pub fn has_terminal_succeeded(&self, id: &str) -> bool {
        self.terminals.has_succeeded(id)
    }

    pub fn replay_terminal(&self, id: &str) -> Option<Replay> {
        self.terminals.replay(id)
    }

    pub fn write_terminal(&self, id: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.terminals.write(id, bytes)
    }

    pub fn resize_terminal(&self, id: &str, rows: u16, columns: u16) {
        self.terminals.resize(id, rows, columns);
    }

    pub fn close_terminal(&self, id: &str) {
        self.terminals.close(id);
    }

    pub fn take_terminal_success(&self, id: &str) -> bool {
        self.terminals.take_success(id)
    }

    pub fn server_inventories(&self) -> Vec<ServerInventory> {
        self.servers
            .lock()
            .unwrap()
            .values()
            .map(|server| ServerInventory {
                slot: server.slot.clone(),
                thread: Some(server.thread),
                config_hash: server.config_hash.clone(),
                era: format_era(server.client.era()).to_owned(),
                hello: server.client.hello().clone(),
                tools_changed: server.client.tools_changed(),
                is_closed: server.client.is_closed(),
                has_screen: server.has_screen,
            })
            .collect()
    }

    pub fn screen_inventories(&self) -> Vec<ScreenInventory> {
        self.screens
            .all_open()
            .into_iter()
            .map(|(thread, open)| ScreenInventory { thread, open })
            .collect()
    }

    pub fn terminal_inventories(&self) -> (Vec<TerminalInventory>, Vec<String>) {
        let open = self
            .terminals
            .list_open()
            .into_iter()
            .map(|(id, end)| TerminalInventory { id, end })
            .collect();
        let succeeded = self.terminals.list_succeeded();
        (open, succeeded)
    }

    pub fn can_drain(&self) -> bool {
        !self.screens.has_any()
            && self.terminals.is_empty()
            && self.active_requests.load(Ordering::SeqCst) == 0
    }

    pub async fn stop_all_servers(&self) {
        let servers: Vec<Arc<ManagedServer>> = std::mem::take(&mut *self.servers.lock().unwrap())
            .into_values()
            .collect();
        for server in servers {
            server.client.end().await;
        }
    }

    pub async fn stop_all(&self) {
        self.terminals.close_all();
        self.stop_all_servers().await;
    }
}

pub fn format_era(era: Era) -> &'static str {
    match era {
        Era::Handshake => "handshake",
        Era::Stateless => "stateless",
    }
}

pub fn parse_era(text: &str) -> Option<Era> {
    match text {
        "handshake" => Some(Era::Handshake),
        "stateless" => Some(Era::Stateless),
        _ => None,
    }
}
