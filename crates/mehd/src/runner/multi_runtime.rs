use super::{
    Attached, CallContext, CallId, HostCall, Inventory, LOCALHOST, LocalServerSpec, NO_SANDBOX,
    NoAnswer, ProgramMatch, Refusal, Replay, RunId, RunningScript, Runtime, ScreenStream,
    StartResult, StartScript, StartSession, StartedLocalServer, TelemetryConfig, TerminalSpec,
    Used, Uses, client::Runners, starting::Starts,
};
use crate::{
    adapter::{Reply, Work},
    commands::{AskToRun, Run},
    habitat::sandbox::SandboxRequest,
};
use meh_daemon_common::{mcp_servers::ServerLifetime, ports::takes_connections};
use meh_link::{
    api::{Drew, InTurn, Input, OnScreen, Open, Said, ScreenRef, Takes},
    habitat::SandboxUnavailable,
    pairing::Bytes,
    release::Version,
};
use meh_proto::{extension::Works, id::ThreadId, profile::Harness};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};
use tokio::{
    sync::{broadcast, mpsc, watch},
    task::JoinSet,
};

const TERMINAL_OUTPUT_CAPACITY: usize = 1024;
const NO_SANDBOX_COMMANDS: &str = "commands of extensions don't work in a sandbox yet";
const PATH: &str = "PATH";
const WRONG_THREAD_ERROR: &str = "that's another thread";

pub trait SandboxHandle: Starts {
    fn socket_dir(&self) -> PathBuf;
    fn ensure_proxy_open(&self) -> Result<(), String>;
    fn preview_host(&self) -> Option<&'static str>;
    fn probe_local_port(&self, port: u16) -> Result<bool, String>;
    fn rewrite_path(&self, path: String) -> String;
    fn passes_sign_in_precheck(&self) -> bool;
    fn prepare_session(self: Arc<Self>, spec: StartSession) -> Reply<'static, StartSession>;
}

pub trait SandboxProvider: Send + Sync {
    fn check_available(&self) -> Reply<'_, (), SandboxUnavailable>;
    fn existing_threads(&self) -> BTreeSet<ThreadId>;
    fn sandbox_for(&self, thread: ThreadId) -> Result<Option<Arc<dyn SandboxHandle>>, String>;
    fn forget_thread(&self, thread: ThreadId);
}

struct ThreadScopedHostCall {
    thread: ThreadId,
    host: Arc<dyn HostCall>,
}

impl ThreadScopedHostCall {
    fn matches_thread(&self, thread: ThreadId) -> bool {
        if thread != self.thread {
            tracing::warn!(thread = %self.thread, "a sandbox spoke for another thread");
        }
        thread == self.thread
    }
}

impl HostCall for ThreadScopedHostCall {
    fn elicit(&self, request: meh_link::api::gateway_rpc::Elicit) -> Work<Value> {
        if self.matches_thread(request.thread) {
            self.host.elicit(request)
        } else {
            Box::pin(async { meh_harness::elicitation::cancel_result() })
        }
    }

    fn call(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value> {
        match self.matches_thread(thread) {
            true => self.host.call(thread, context, name, arguments),
            false => Box::pin(async { Value::Null }),
        }
    }

    fn ask_server(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        method: String,
        params: Value,
    ) -> Work<Result<Value, Refusal>> {
        match self.matches_thread(thread) {
            true => self.host.ask_server(thread, context, name, method, params),
            false => Box::pin(async { Err(WRONG_THREAD_ERROR.into()) }),
        }
    }

    fn run_command(&self, thread: ThreadId, _: AskToRun) -> Work<Result<Option<Run>, String>> {
        let why = match self.matches_thread(thread) {
            true => NO_SANDBOX_COMMANDS,
            false => WRONG_THREAD_ERROR,
        };
        Box::pin(async { Err(why.to_owned()) })
    }

    fn call_done(&self, thread: ThreadId, call_id: CallId) {
        if self.matches_thread(thread) {
            self.host.call_done(thread, call_id);
        }
    }
}

impl Inventory {
    pub(super) fn retain_thread(&mut self, thread: ThreadId) {
        let is_thread = |its: ThreadId| its == thread;
        let matches_id = |id: &str| parse_thread_id(id) == Some(thread);
        self.sessions.retain(|its| is_thread(its.thread));
        self.scripts.retain(|its| is_thread(its.thread));
        self.servers
            .retain(|its| its.thread == Some(thread) && matches_id(&its.slot));
        self.screens.retain(|its| is_thread(its.thread));
        self.terminals.retain(|its| matches_id(&its.id));
        self.succeeded_terminals.retain(|id| matches_id(id));
        self.pending_calls.retain(|its| is_thread(its.thread));
    }
}

impl Attached {
    fn extend(&mut self, more: Self) {
        self.sessions.extend(more.sessions);
        self.scripts.extend(more.scripts);
        self.servers.extend(more.servers);
        self.pending_calls.extend(more.pending_calls);
    }
}

fn ensure_proxy_open(sandbox: Option<Arc<dyn SandboxHandle>>) -> Result<(), String> {
    sandbox.map_or(Ok(()), |sandbox| sandbox.ensure_proxy_open())
}

pub fn thread_terminal_id(thread: ThreadId) -> String {
    format!("thread-{thread}")
}

fn parse_thread_id(id: &str) -> Option<ThreadId> {
    let prefixes = ["thread-", "c:", "e:"];
    let rest = prefixes.iter().find_map(|prefix| id.strip_prefix(prefix))?;
    rest.split(':').next()?.parse().ok()
}

fn is_sandbox_extension_server(
    sandbox_runners: &Arc<Runners>,
    host_runners: &Arc<Runners>,
    thread: ThreadId,
    by: &str,
) -> bool {
    let is_open = |runners: &Arc<Runners>, lifetime: ServerLifetime| {
        let slot = lifetime.slot(thread, by);
        !runners.local_server_is_closed(&slot)
    };
    is_open(sandbox_runners, ServerLifetime::Thread)
        && !is_open(host_runners, ServerLifetime::Device)
}

pub struct MultiRuntime {
    host_runners: Arc<Runners>,
    sandboxes: Arc<dyn SandboxProvider>,
    host_call: Arc<dyn HostCall>,
    sandbox_runners: Mutex<BTreeMap<ThreadId, Arc<Runners>>>,
    terminal_output: broadcast::Sender<(String, u64, Bytes)>,
    screen_used_tx: mpsc::UnboundedSender<Used>,
    screen_used_rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Used>>>,
}

impl MultiRuntime {
    pub fn new(
        host_runners: Arc<Runners>,
        sandboxes: Arc<dyn SandboxProvider>,
        host_call: Arc<dyn HostCall>,
    ) -> Arc<Self> {
        let (terminal_output, _) = broadcast::channel(TERMINAL_OUTPUT_CAPACITY);
        let (screen_used_tx, screen_used_rx) = mpsc::unbounded_channel();
        let multi = Arc::new(Self {
            host_runners,
            sandboxes,
            host_call,
            sandbox_runners: Mutex::default(),
            terminal_output,
            screen_used_tx,
            screen_used_rx: Arc::new(tokio::sync::Mutex::new(screen_used_rx)),
        });
        multi.forward_events(&multi.host_runners, None);
        multi
    }

    fn forward_events(&self, runners: &Arc<Runners>, only: Option<ThreadId>) {
        let allows = move |thread: Option<ThreadId>| only.is_none() || thread == only;
        if let Some(mut rx) = runners.terminal_output() {
            let tx = self.terminal_output.clone();
            tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(output) if allows(parse_thread_id(&output.0)) => {
                            let _ = tx.send(output);
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
            });
        }
        let (runners, tx) = (Arc::downgrade(runners), self.screen_used_tx.clone());
        let host_runners = Arc::downgrade(&self.host_runners);
        let matches_source = move |runners: &Weak<Runners>, used: &Used| {
            let pair = runners.upgrade().zip(host_runners.upgrade());
            let pair = pair.filter(|_| allows(Some(used.thread)));
            pair.is_some_and(|(runners, host_runners)| {
                only.is_none()
                    || is_sandbox_extension_server(
                        &runners,
                        &host_runners,
                        used.thread,
                        &used.screen.by,
                    )
            })
        };
        tokio::spawn(async move {
            while let Some(next) = runners.upgrade().map(|runners| runners.next_used()) {
                match next.await {
                    Some(used) if matches_source(&runners, &used) => drop(tx.send(used)),
                    Some(_) => {}
                    None => return,
                }
            }
        });
    }

    fn runners_for_thread(&self, thread: ThreadId) -> Result<Arc<Runners>, String> {
        let Some(sandbox) = self.sandboxes.sandbox_for(thread)? else {
            return Ok(self.host_runners.clone());
        };
        let mut all = self.sandbox_runners.lock().unwrap();
        if let Some(runners) = all.get(&thread) {
            return Ok(runners.clone());
        }
        let host = Arc::new(ThreadScopedHostCall {
            thread,
            host: self.host_call.clone(),
        });
        let runners = Runners::in_sandbox(
            sandbox.clone(),
            sandbox.socket_dir(),
            host,
            Version::own(),
            self.host_runners.screens_news(),
            thread,
        );
        self.forward_events(&runners, Some(thread));
        all.insert(thread, runners.clone());
        Ok(runners)
    }

    fn all_runners_for_thread(&self, thread: ThreadId) -> Result<Vec<Arc<Runners>>, String> {
        let thread_runners = self.runners_for_thread(thread)?;
        let host_runners =
            (!Arc::ptr_eq(&thread_runners, &self.host_runners)).then(|| self.host_runners.clone());
        Ok(host_runners.into_iter().chain([thread_runners]).collect())
    }

    fn screens_for_thread(&self, thread: ThreadId) -> Result<Vec<OnScreen>, String> {
        let thread_runners = self.runners_for_thread(thread)?;
        let mut all = self.host_runners.screens_of(thread);
        if !Arc::ptr_eq(&thread_runners, &self.host_runners) {
            let mut in_sandbox = thread_runners.screens_of(thread);
            in_sandbox.retain(|screen| {
                is_sandbox_extension_server(&thread_runners, &self.host_runners, thread, &screen.by)
            });
            all.extend(in_sandbox);
        }
        Ok(all)
    }

    fn runners_for_screen(&self, thread: ThreadId, by: &str) -> Result<Arc<Runners>, String> {
        let thread_runners = self.runners_for_thread(thread)?;
        let in_sandbox = !Arc::ptr_eq(&thread_runners, &self.host_runners)
            && is_sandbox_extension_server(&thread_runners, &self.host_runners, thread, by);
        Ok(match in_sandbox {
            true => thread_runners,
            false => self.host_runners.clone(),
        })
    }

    fn runners_for_id(&self, id: &str) -> Result<Arc<Runners>, String> {
        match parse_thread_id(id) {
            Some(thread) => self.runners_for_thread(thread),
            None => Ok(self.host_runners.clone()),
        }
    }

    fn rewrite_thread_path(
        &self,
        thread: Option<ThreadId>,
        path: Option<&mut String>,
    ) -> Result<(), String> {
        let sandbox = thread
            .map(|thread| self.sandboxes.sandbox_for(thread))
            .transpose()?;
        if let (Some(sandbox), Some(path)) = (sandbox.flatten(), path) {
            *path = sandbox.rewrite_path(std::mem::take(path));
        }
        Ok(())
    }

    fn sandbox_runners_snapshot(&self) -> Vec<(ThreadId, Arc<Runners>)> {
        let all = self.sandbox_runners.lock().unwrap();
        all.iter()
            .map(|(thread, runners)| (*thread, runners.clone()))
            .collect()
    }

    fn all_runners(&self) -> Vec<Arc<Runners>> {
        let sandboxes = self
            .sandbox_runners_snapshot()
            .into_iter()
            .map(|(_, runners)| runners);
        std::iter::once(self.host_runners.clone())
            .chain(sandboxes)
            .collect()
    }

    async fn for_each_runner<F>(&self, action: impl Fn(Arc<Runners>) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let all = self.all_runners().into_iter().map(action);
        all.collect::<JoinSet<()>>().join_all().await;
    }

    pub async fn attach_all(&self, threads_restored: bool) -> Result<Attached, String> {
        let mut attached = self.host_runners.attach_all(threads_restored).await?;
        for thread in self.sandboxes.existing_threads() {
            let Ok(Some(sandbox)) = self.sandboxes.sandbox_for(thread) else {
                continue;
            };
            let runners = self.runners_for_thread(thread)?;
            let sandbox_attached = match runners.attach_all(threads_restored).await {
                Ok(sandbox_attached) => sandbox_attached,
                Err(error) => {
                    tracing::warn!(%thread, "exception.message" = %error, "couldn't find what runs in a sandbox");
                    continue;
                }
            };
            if !runners.is_running() {
                self.sandbox_runners.lock().unwrap().remove(&thread);
                if let Err(error) = sandbox.clears().await {
                    tracing::warn!(%thread, "exception.message" = %error, "couldn't end what a sandbox left");
                }
                continue;
            }
            attached.sessions.remove(&thread);
            attached.scripts.remove(&thread);
            attached.extend(sandbox_attached);
        }
        Ok(attached)
    }

    pub async fn begin_all(
        &self,
        acked: BTreeMap<ThreadId, (RunId, u64)>,
        tokens: super::TokenBundle,
        telemetry: Option<TelemetryConfig>,
    ) {
        let mut sandbox_runners: BTreeMap<_, _> =
            self.sandbox_runners_snapshot().into_iter().collect();
        sandbox_runners.retain(|_, runners| runners.is_running());
        let acked_for = |only: Option<ThreadId>| {
            let matches = |thread| match only {
                Some(only) => thread == only,
                None => !sandbox_runners.contains_key(&thread),
            };
            let filtered = acked.iter().filter(|(thread, _)| matches(**thread));
            filtered
                .map(|(_, (run, seq))| (run.clone(), *seq))
                .collect()
        };
        self.host_runners
            .begin_all(acked_for(None), tokens, telemetry)
            .await;
        for (&thread, runners) in &sandbox_runners {
            if let Err(error) = self
                .sandboxes
                .sandbox_for(thread)
                .and_then(ensure_proxy_open)
            {
                tracing::warn!(%thread, "exception.message" = %error, "couldn't open a sandbox's door");
            }
            runners
                .begin_all(acked_for(Some(thread)), super::TokenBundle::default(), None)
                .await;
        }
    }

    pub async fn prepare_detach(&self) {
        self.for_each_runner(|runners| async move { runners.prepare_detach().await })
            .await;
    }

    pub fn close_connections(&self) {
        for runners in self.all_runners() {
            runners.close_connections();
        }
    }

    pub async fn shutdown_all(&self) {
        self.for_each_runner(|runners| async move { runners.shutdown_all().await })
            .await;
    }

    pub fn runtime(self: &Arc<Self>) -> Arc<dyn Runtime> {
        Arc::new(self.clone())
    }
}

impl Runtime for Arc<MultiRuntime> {
    fn start_session(&self, spec: StartSession) -> Reply<'_, StartResult> {
        Box::pin(async move {
            let spec = match self.sandboxes.sandbox_for(spec.thread)? {
                Some(sandbox) if !sandbox.passes_sign_in_precheck() => {
                    return Ok(StartResult::NotSignedIn);
                }
                Some(sandbox) => sandbox.prepare_session(spec).await?,
                None => spec,
            };
            let runners = self.runners_for_thread(spec.thread)?;
            runners.start_session(spec).await
        })
    }

    fn start_script(&self, mut spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move {
            self.rewrite_thread_path(Some(spec.thread), spec.path.as_mut())?;
            self.runners_for_thread(spec.thread)?
                .start_script(spec)
                .await
        })
    }

    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            let mut host_threads = vec![];
            let mut failure: Option<String> = None;
            for thread in threads {
                match self.sandboxes.sandbox_for(*thread) {
                    Ok(None) => host_threads.push(*thread),
                    Ok(Some(_)) => {
                        match self.runners_for_thread(*thread) {
                            Ok(runners) => {
                                if let Err(error) = runners
                                    .stop_processes(&[*thread], program_match.clone())
                                    .await
                                {
                                    failure.get_or_insert(error);
                                }
                            }
                            Err(error) => {
                                failure.get_or_insert(error);
                            }
                        }
                        if program_match.is_none()
                            && let Err(error) = self.host_runners.stop_thread_servers(*thread).await
                        {
                            failure.get_or_insert(error);
                        }
                    }
                    Err(error) => {
                        tracing::warn!("exception.message" = %error, "couldn't find where a thread runs");
                    }
                }
            }
            if let Err(error) = self
                .host_runners
                .stop_processes(&host_threads, program_match)
                .await
            {
                failure.get_or_insert(error);
            }
            match failure {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
    }

    fn has_sandbox(&self, thread: ThreadId) -> Result<bool, String> {
        Ok(self.sandboxes.sandbox_for(thread)?.is_some())
    }

    fn preview_host(&self, thread: ThreadId) -> Option<&'static str> {
        match self.sandboxes.sandbox_for(thread).ok()? {
            Some(sandbox) => sandbox.preview_host(),
            None => Some(LOCALHOST),
        }
    }

    fn probe_local_port(&self, thread: ThreadId, port: u16) -> Result<bool, String> {
        match self.sandboxes.sandbox_for(thread)? {
            Some(sandbox) => sandbox.probe_local_port(port),
            None => Ok(takes_connections(port)),
        }
    }

    fn check_sandboxes_available(&self) -> Reply<'_, (), SandboxUnavailable> {
        self.sandboxes.check_available()
    }

    fn sandbox_request(
        &self,
        thread: ThreadId,
        request: SandboxRequest,
    ) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async move {
            match self.sandboxes.sandbox_for(thread)? {
                Some(_) => {
                    self.runners_for_thread(thread)?
                        .sandbox_request(thread, request)
                        .await
                }
                None => Err(NO_SANDBOX.to_owned().into()),
            }
        })
    }

    fn running_sandboxes(&self) -> Vec<ThreadId> {
        let all = self.sandbox_runners_snapshot().into_iter();
        all.filter(|(_, runners)| runners.is_running())
            .map(|(thread, _)| thread)
            .collect()
    }

    fn close_idle_sandbox(&self, thread: ThreadId) -> Reply<'_, bool> {
        Box::pin(async move {
            match self.sandboxes.sandbox_for(thread)? {
                Some(_) => Ok(self.runners_for_thread(thread)?.close_if_idle().await),
                None => Ok(false),
            }
        })
    }

    fn stop_sandbox(&self, thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async move {
            let runners = self.sandbox_runners.lock().unwrap().remove(&thread);
            if let Some(runners) = runners {
                runners.end_all().await?;
            }
            if let Some(sandbox) = self.sandboxes.sandbox_for(thread)? {
                sandbox.clears().await?;
            }
            self.sandboxes.forget_thread(thread);
            Ok(())
        })
    }

    fn stop_server(&self, thread: ThreadId, port: u16) -> Reply<'_, ()> {
        Box::pin(async move {
            self.runners_for_thread(thread)?
                .stop_server(thread, port)
                .await
        })
    }

    fn runners(&self) -> Vec<u32> {
        let all = self.all_runners().into_iter();
        all.flat_map(|runners| runners.runners()).collect()
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async move {
            let mut all = self.host_runners.uses().await?;
            for (thread, runners) in self.sandbox_runners_snapshot() {
                let Ok(mut sandbox_uses) = runners.uses().await else {
                    continue;
                };
                sandbox_uses.keep_only(|one| one == thread);
                all.or_what_another_saw(sandbox_uses);
            }
            Ok(all)
        })
    }

    fn ack(&self, run_id: &str, seq: u64) {
        for runners in self.all_runners() {
            runners.ack(run_id, seq);
        }
    }

    fn ack_script(&self, script_id: &str) {
        for runners in self.all_runners() {
            runners.ack_script(script_id);
        }
    }

    fn is_runner_old(&self, runner_id: &str) -> bool {
        let mut all = self.all_runners().into_iter();
        all.any(|runners| runners.is_runner_old(runner_id))
    }

    fn using_paths(&self) -> Vec<PathBuf> {
        let all = self.all_runners().into_iter();
        all.flat_map(|runners| runners.using_paths()).collect()
    }

    fn open_harnesses(&self) -> BTreeSet<Harness> {
        let all = self.all_runners().into_iter();
        all.flat_map(|runners| runners.open_harnesses()).collect()
    }

    fn set_tokens(&self, tokens: super::TokenBundle) {
        self.host_runners.set_tokens(tokens);
    }

    fn set_telemetry(&self, telemetry: TelemetryConfig) {
        self.host_runners.set_telemetry(telemetry);
    }

    fn start_local_server(
        &self,
        mut spec: LocalServerSpec,
    ) -> Reply<'_, StartedLocalServer, Refusal> {
        Box::pin(async move {
            let thread = parse_thread_id(&spec.slot);
            self.rewrite_thread_path(thread, spec.environment.get_mut(PATH))?;
            let runners = self.runners_for_id(&spec.slot).map_err(Refusal::from)?;
            runners.start_local_server(spec).await
        })
    }

    fn local_server_request_with<'a>(
        &'a self,
        slot: &'a str,
        method: &'a str,
        params: Value,
        elicitation: Option<meh_proto::id::QuestionId>,
    ) -> Reply<'a, Value, Refusal> {
        Box::pin(async move {
            let runners = self.runners_for_id(slot).map_err(Refusal::from)?;
            runners
                .local_server_request_with(slot, method, params, elicitation)
                .await
        })
    }

    fn local_server_list_tools<'a>(&'a self, slot: &'a str) -> Reply<'a, Vec<Value>, Refusal> {
        Box::pin(async move {
            let runners = self.runners_for_id(slot).map_err(Refusal::from)?;
            runners.local_server_list_tools(slot).await
        })
    }

    fn local_server_is_closed(&self, slot: &str) -> bool {
        self.runners_for_id(slot)
            .map_or(true, |runners| runners.local_server_is_closed(slot))
    }

    fn local_server_tools_changed(&self, slot: &str) -> bool {
        self.runners_for_id(slot)
            .is_ok_and(|runners| runners.local_server_tools_changed(slot))
    }

    fn stop_local_server<'a>(&'a self, slot: &'a str) -> Reply<'a, ()> {
        Box::pin(async move { self.runners_for_id(slot)?.stop_local_server(slot).await })
    }

    fn stop_thread_servers(&self, thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async move {
            for runners in self.all_runners_for_thread(thread)? {
                runners.stop_thread_servers(thread).await?;
            }
            Ok(())
        })
    }

    fn see_screens(&self, thread: ThreadId, after: u64) -> Reply<'_, Open> {
        Box::pin(async move {
            let at = self.host_runners.screens_news().after(thread, after).await;
            let all = self.screens_for_thread(thread)?;
            Ok(Open { at, all })
        })
    }

    fn all_screens(&self) -> BTreeMap<ThreadId, BTreeSet<ScreenRef>> {
        let mut all = self.host_runners.all_screens();
        all.retain(|thread, _| self.runners_for_thread(*thread).is_ok());
        for (thread, runners) in self.sandbox_runners_snapshot() {
            let current = self.runners_for_thread(thread);
            if !current.is_ok_and(|current| Arc::ptr_eq(&current, &runners)) {
                continue;
            }
            let open = runners.all_screens().remove(&thread);
            let mut open = open.unwrap_or_default();
            open.retain(|screen| {
                is_sandbox_extension_server(&runners, &self.host_runners, thread, &screen.by)
            });
            all.entry(thread).or_default().extend(open);
        }
        all
    }

    fn screens_change(&self) -> Option<watch::Receiver<()>> {
        Some(self.host_runners.screens_news().change())
    }

    fn has_screen(&self, thread: ThreadId, by: &str, id: &str) -> bool {
        self.runners_for_screen(thread, by)
            .is_ok_and(|runners| runners.has_screen(thread, by, id))
    }

    fn follow_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        takes: Takes,
    ) -> Reply<'a, ScreenStream> {
        Box::pin(async move {
            let runners = self.runners_for_screen(thread, by)?;
            runners.follow_screen(thread, by, id, takes).await
        })
    }

    fn drew_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        drew: Drew,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            let runners = self.runners_for_screen(thread, by)?;
            runners.drew_screen(thread, by, id, drew).await
        })
    }

    fn look_at_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
    ) -> Reply<'a, Option<Bytes>> {
        Box::pin(async move {
            let runners = self.runners_for_screen(thread, by)?;
            runners.look_at_screen(thread, by, id).await
        })
    }

    fn use_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        inputs: Vec<Input>,
        in_turn: Option<InTurn>,
    ) -> Reply<'a, Option<Said>> {
        Box::pin(async move {
            let runners = self.runners_for_screen(thread, by)?;
            runners.use_screen(thread, by, id, inputs, in_turn).await
        })
    }

    fn start_terminal(&self, mut spec: TerminalSpec) -> Reply<'_, ()> {
        Box::pin(async move {
            self.rewrite_thread_path(parse_thread_id(&spec.id), spec.environment.get_mut(PATH))?;
            self.runners_for_id(&spec.id)?.start_terminal(spec).await
        })
    }

    fn is_terminal_open(&self, id: &str) -> bool {
        self.runners_for_id(id)
            .is_ok_and(|runners| runners.is_terminal_open(id))
    }

    fn has_terminal_succeeded(&self, id: &str) -> bool {
        self.runners_for_id(id)
            .is_ok_and(|runners| runners.has_terminal_succeeded(id))
    }

    fn take_terminal_success(&self, id: &str) -> bool {
        self.runners_for_id(id)
            .is_ok_and(|runners| runners.take_terminal_success(id))
    }

    fn replay_terminal<'a>(&'a self, id: &'a str) -> Reply<'a, Option<Replay>> {
        Box::pin(async move { self.runners_for_id(id)?.replay_terminal(id).await })
    }

    fn write_terminal<'a>(&'a self, id: &'a str, bytes: Vec<u8>) -> Reply<'a, ()> {
        Box::pin(async move { self.runners_for_id(id)?.write_terminal(id, bytes).await })
    }

    fn resize_terminal(&self, id: &str, rows: u16, columns: u16) {
        if let Ok(runners) = self.runners_for_id(id) {
            runners.resize_terminal(id, rows, columns);
        }
    }

    fn close_terminal(&self, id: &str) {
        if let Ok(runners) = self.runners_for_id(id) {
            runners.close_terminal(id);
        }
    }

    fn terminal_output(&self) -> Option<broadcast::Receiver<(String, u64, Bytes)>> {
        Some(self.terminal_output.subscribe())
    }

    fn screen_used(&self) -> Work<Used> {
        let screen_used_rx = self.screen_used_rx.clone();
        Box::pin(async move {
            match screen_used_rx.lock().await.recv().await {
                Some(used) => used,
                None => std::future::pending().await,
            }
        })
    }

    fn extension_works(&self) -> Work<(String, Works)> {
        self.host_runners.extension_works()
    }
}

#[cfg(test)]
mod tests;
