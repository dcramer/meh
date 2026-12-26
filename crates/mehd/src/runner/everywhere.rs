use super::{
    Attached, CallContext, CallId, HostCall, Inventory, LOCALHOST, LocalServerSpec, NO_SANDBOX,
    NoAnswer, ProgramMatch, Refusal, Replay, RunId, RunningScript, Runtime, ScreenStream,
    StartResult, StartScript, StartSession, StartedLocalServer, TerminalSpec, Used, Uses,
    client::Runners, starting::Starts,
};
use crate::{
    adapter::{Reply, Work},
    commands::{AskToRun, Run},
    habitat::sandbox::Asked,
    mcp_servers::ServerLifetime,
    ports::takes_connections,
};
use meh_link::{
    api::{Drew, InTurn, Input, OnScreen, Open, Said, ScreenRef, Takes},
    habitat::WhyNot,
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

const MOST_UNREAD: usize = 1024;
const NO_COMMANDS: &str = "commands of extensions don't work in a sandbox yet";
const PATH: &str = "PATH";
const NOT_ITS_OWN: &str = "that's another thread";

pub trait ItsRoom: Starts {
    fn sockets(&self) -> PathBuf;
    fn opens(&self) -> Result<(), String>;
    fn leads_in(&self) -> Option<&'static str>;
    fn serves(&self, port: u16) -> Result<bool, String>;
    fn path(&self, given: String) -> String;
    fn is_signed_in(&self) -> bool;
    fn fits(self: Arc<Self>, spec: StartSession) -> Reply<'static, StartSession>;
}

pub trait Rooms: Send + Sync {
    fn check(&self) -> Reply<'_, (), WhyNot>;
    fn made(&self) -> BTreeSet<ThreadId>;
    fn room_of(&self, thread: ThreadId) -> Result<Option<Arc<dyn ItsRoom>>, String>;
    fn leaves(&self, thread: ThreadId);
}

struct OnlyFor {
    thread: ThreadId,
    host: Arc<dyn HostCall>,
}

impl OnlyFor {
    fn is_it(&self, thread: ThreadId) -> bool {
        if thread != self.thread {
            tracing::warn!(thread = %self.thread, "a sandbox spoke for another thread");
        }
        thread == self.thread
    }
}

impl HostCall for OnlyFor {
    fn call(
        &self,
        thread: ThreadId,
        context: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value> {
        match self.is_it(thread) {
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
        match self.is_it(thread) {
            true => self.host.ask_server(thread, context, name, method, params),
            false => Box::pin(async { Err(NOT_ITS_OWN.into()) }),
        }
    }

    fn run_command(&self, thread: ThreadId, asked: AskToRun) -> Work<Result<Option<Run>, String>> {
        drop(asked);
        let why = match self.is_it(thread) {
            true => NO_COMMANDS,
            false => NOT_ITS_OWN,
        };
        Box::pin(async { Err(why.to_owned()) })
    }

    fn call_done(&self, thread: ThreadId, call_id: CallId) {
        if self.is_it(thread) {
            self.host.call_done(thread, call_id);
        }
    }
}

impl Inventory {
    pub(super) fn keep_only(&mut self, thread: ThreadId) {
        let is_its = |its: ThreadId| its == thread;
        let its_own = |id: &str| with_its_thread(id) == Some(thread);
        self.sessions.retain(|its| is_its(its.thread));
        self.scripts.retain(|its| is_its(its.thread));
        self.servers
            .retain(|its| its.thread == Some(thread) && its_own(&its.slot));
        self.screens.retain(|its| is_its(its.thread));
        self.terminals.retain(|its| its_own(&its.id));
        self.succeeded_terminals.retain(|id| its_own(id));
        self.pending_calls.retain(|its| is_its(its.thread));
    }
}

impl Attached {
    fn add(&mut self, more: Self) {
        self.sessions.extend(more.sessions);
        self.scripts.extend(more.scripts);
        self.servers.extend(more.servers);
        self.pending_calls.extend(more.pending_calls);
    }
}

fn opened(room: Option<Arc<dyn ItsRoom>>) -> Result<(), String> {
    room.map_or(Ok(()), |room| room.opens())
}

pub fn terminal_of(thread: ThreadId) -> String {
    format!("thread-{thread}")
}

fn with_its_thread(id: &str) -> Option<ThreadId> {
    let kinds = ["thread-", "c:", "e:"];
    let rest = kinds.iter().find_map(|kind| id.strip_prefix(kind))?;
    rest.split(':').next()?.parse().ok()
}

fn serves_from_a_room(
    room: &Arc<Runners>,
    on_host: &Arc<Runners>,
    thread: ThreadId,
    by: &str,
) -> bool {
    let is_open = |runners: &Arc<Runners>, runs: ServerLifetime| {
        let slot = runs.slot(thread, by);
        !runners.runtime().local_server_is_closed(&slot)
    };
    is_open(room, ServerLifetime::Thread) && !is_open(on_host, ServerLifetime::Device)
}

pub struct Everywhere {
    on_host: Arc<Runners>,
    rooms: Arc<dyn Rooms>,
    host: Arc<dyn HostCall>,
    in_rooms: Mutex<BTreeMap<ThreadId, Arc<Runners>>>,
    terminal_output: broadcast::Sender<(String, u64, Bytes)>,
    says_used: mpsc::UnboundedSender<Used>,
    used: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Used>>>,
}

impl Everywhere {
    pub fn new(on_host: Arc<Runners>, rooms: Arc<dyn Rooms>, host: Arc<dyn HostCall>) -> Arc<Self> {
        let (terminal_output, _) = broadcast::channel(MOST_UNREAD);
        let (says_used, used) = mpsc::unbounded_channel();
        let it = Arc::new(Self {
            on_host,
            rooms,
            host,
            in_rooms: Mutex::default(),
            terminal_output,
            says_used,
            used: Arc::new(tokio::sync::Mutex::new(used)),
        });
        it.passes_on(&it.on_host, None);
        it
    }

    fn passes_on(&self, runners: &Arc<Runners>, only: Option<ThreadId>) {
        let may = move |thread: Option<ThreadId>| only.is_none() || thread == only;
        let runtime = runners.runtime();
        if let Some(mut said) = runtime.terminal_output() {
            let on = self.terminal_output.clone();
            tokio::spawn(async move {
                loop {
                    match said.recv().await {
                        Ok(output) if may(with_its_thread(&output.0)) => {
                            let _ = on.send(output);
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
            });
        }
        let (runners, on) = (Arc::downgrade(runners), self.says_used.clone());
        let on_host = Arc::downgrade(&self.on_host);
        let is_its_own = move |its: &Weak<Runners>, used: &Used| {
            let both = its.upgrade().zip(on_host.upgrade());
            let both = both.filter(|_| may(Some(used.thread)));
            both.is_some_and(|(its, on_host)| {
                only.is_none() || serves_from_a_room(&its, &on_host, used.thread, &used.screen.by)
            })
        };
        tokio::spawn(async move {
            while let Some(next) = runners.upgrade().map(|its| its.next_used()) {
                match next.await {
                    Some(used) if is_its_own(&runners, &used) => drop(on.send(used)),
                    Some(_) => {}
                    None => return,
                }
            }
        });
    }

    fn runners_of(&self, thread: ThreadId) -> Result<Arc<Runners>, String> {
        let Some(room) = self.rooms.room_of(thread)? else {
            return Ok(self.on_host.clone());
        };
        let mut all = self.in_rooms.lock().unwrap();
        if let Some(runners) = all.get(&thread) {
            return Ok(runners.clone());
        }
        let host = Arc::new(OnlyFor {
            thread,
            host: self.host.clone(),
        });
        let runners = Runners::in_a_room(
            room.clone(),
            room.sockets(),
            host,
            Version::own(),
            self.on_host.screens_news(),
            thread,
        );
        self.passes_on(&runners, Some(thread));
        all.insert(thread, runners.clone());
        Ok(runners)
    }

    fn of(&self, thread: ThreadId) -> Result<Arc<dyn Runtime>, String> {
        Ok(self.runners_of(thread)?.runtime())
    }

    fn all_of(&self, thread: ThreadId) -> Result<Vec<Arc<dyn Runtime>>, String> {
        let its = self.runners_of(thread)?;
        let on_host = (!Arc::ptr_eq(&its, &self.on_host)).then(|| self.on_host.clone());
        let all = on_host.into_iter().chain([its]);
        Ok(all.map(|runners| runners.runtime()).collect())
    }

    fn screens_of(&self, thread: ThreadId) -> Result<Vec<OnScreen>, String> {
        let its = self.runners_of(thread)?;
        let mut all = self.on_host.screens_of(thread);
        if !Arc::ptr_eq(&its, &self.on_host) {
            let mut in_room = its.screens_of(thread);
            in_room.retain(|screen| serves_from_a_room(&its, &self.on_host, thread, &screen.by));
            all.extend(in_room);
        }
        Ok(all)
    }

    fn with_screen(&self, thread: ThreadId, by: &str) -> Result<Arc<dyn Runtime>, String> {
        let its = self.runners_of(thread)?;
        let is_in_room = !Arc::ptr_eq(&its, &self.on_host)
            && serves_from_a_room(&its, &self.on_host, thread, by);
        Ok(match is_in_room {
            true => its.runtime(),
            false => self.on_host.runtime(),
        })
    }

    fn named(&self, id: &str) -> Result<Arc<dyn Runtime>, String> {
        match with_its_thread(id) {
            Some(thread) => self.of(thread),
            None => Ok(self.on_host.runtime()),
        }
    }

    fn finds_programs(
        &self,
        thread: Option<ThreadId>,
        path: Option<&mut String>,
    ) -> Result<(), String> {
        let room = thread
            .map(|thread| self.rooms.room_of(thread))
            .transpose()?;
        if let (Some(room), Some(path)) = (room.flatten(), path) {
            *path = room.path(std::mem::take(path));
        }
        Ok(())
    }

    fn in_rooms(&self) -> Vec<(ThreadId, Arc<Runners>)> {
        let all = self.in_rooms.lock().unwrap();
        all.iter()
            .map(|(thread, runners)| (*thread, runners.clone()))
            .collect()
    }

    fn all(&self) -> Vec<Arc<Runners>> {
        let rooms = self.in_rooms().into_iter().map(|(_, runners)| runners);
        std::iter::once(self.on_host.clone()).chain(rooms).collect()
    }

    async fn each<F>(&self, does: impl Fn(Arc<Runners>) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let all = self.all().into_iter().map(does);
        all.collect::<JoinSet<()>>().join_all().await;
    }

    pub async fn attach_all(&self, threads_restored: bool) -> Result<Attached, String> {
        let mut attached = self.on_host.attach_all(threads_restored).await?;
        for thread in self.rooms.made() {
            let Ok(Some(room)) = self.rooms.room_of(thread) else {
                continue;
            };
            let runners = self.runners_of(thread)?;
            let its = match runners.attach_all(threads_restored).await {
                Ok(its) => its,
                Err(error) => {
                    tracing::warn!(%thread, "exception.message" = %error, "couldn't find what runs in a sandbox");
                    continue;
                }
            };
            if !runners.is_running() {
                self.in_rooms.lock().unwrap().remove(&thread);
                if let Err(error) = room.clears().await {
                    tracing::warn!(%thread, "exception.message" = %error, "couldn't end what a sandbox left");
                }
                continue;
            }
            attached.sessions.remove(&thread);
            attached.scripts.remove(&thread);
            attached.add(its);
        }
        Ok(attached)
    }

    pub async fn begin_all(
        &self,
        acked: BTreeMap<ThreadId, (RunId, u64)>,
        tokens: BTreeMap<String, String>,
    ) {
        let mut in_rooms: BTreeMap<_, _> = self.in_rooms().into_iter().collect();
        in_rooms.retain(|_, runners| runners.is_running());
        let of = |only: Option<ThreadId>| {
            let its = |thread| match only {
                Some(only) => thread == only,
                None => !in_rooms.contains_key(&thread),
            };
            let its = acked.iter().filter(|(thread, _)| its(**thread));
            its.map(|(_, (run, seq))| (run.clone(), *seq)).collect()
        };
        self.on_host.begin_all(of(None), tokens).await;
        for (&thread, runners) in &in_rooms {
            if let Err(error) = self.rooms.room_of(thread).and_then(opened) {
                tracing::warn!(%thread, "exception.message" = %error, "couldn't open a sandbox's door");
            }
            runners.begin_all(of(Some(thread)), BTreeMap::new()).await;
        }
    }

    pub async fn prepare_detach(&self) {
        self.each(|its| async move { its.prepare_detach().await })
            .await;
    }

    pub fn close_connections(&self) {
        for runners in self.all() {
            runners.close_connections();
        }
    }

    pub async fn shutdown_all(&self) {
        self.each(|its| async move { its.shutdown_all().await })
            .await;
    }

    pub fn runtime(self: &Arc<Self>) -> Arc<dyn Runtime> {
        Arc::new(self.clone())
    }
}

impl Runtime for Arc<Everywhere> {
    fn start_session(
        &self,
        spec: StartSession,
        program_match: Option<ProgramMatch>,
    ) -> Reply<'_, StartResult> {
        Box::pin(async move {
            let spec = match self.rooms.room_of(spec.thread)? {
                Some(room) if !room.is_signed_in() => return Ok(StartResult::NotSignedIn),
                Some(room) => room.fits(spec).await?,
                None => spec,
            };
            let its = self.of(spec.thread)?;
            its.start_session(spec, program_match).await
        })
    }

    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move {
            let mut spec = spec;
            self.finds_programs(Some(spec.thread), spec.path.as_mut())?;
            self.of(spec.thread)?.start_script(spec).await
        })
    }

    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            let mut on_host = vec![];
            for thread in threads {
                match self.rooms.room_of(*thread) {
                    Ok(None) => on_host.push(*thread),
                    Ok(Some(_)) => {
                        let its = self.of(*thread)?;
                        its.stop_processes(&[*thread], program_match.clone())
                            .await?;
                        if program_match.is_none() {
                            let host = self.on_host.runtime();
                            host.stop_thread_servers(*thread).await?;
                        }
                    }
                    Err(error) => {
                        tracing::warn!("exception.message" = %error, "couldn't find where a thread runs");
                    }
                }
            }
            let host = self.on_host.runtime();
            host.stop_processes(&on_host, program_match).await
        })
    }

    fn has_room(&self, thread: ThreadId) -> Result<bool, String> {
        Ok(self.rooms.room_of(thread)?.is_some())
    }

    fn leads_in(&self, thread: ThreadId) -> Option<&'static str> {
        match self.rooms.room_of(thread).ok()? {
            Some(room) => room.leads_in(),
            None => Some(LOCALHOST),
        }
    }

    fn serves(&self, thread: ThreadId, port: u16) -> Result<bool, String> {
        match self.rooms.room_of(thread)? {
            Some(room) => room.serves(port),
            None => Ok(takes_connections(port)),
        }
    }

    fn can_make_rooms(&self) -> Reply<'_, (), WhyNot> {
        self.rooms.check()
    }

    fn ask_room(&self, thread: ThreadId, asked: Asked) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async move {
            match self.rooms.room_of(thread)? {
                Some(_) => self.of(thread)?.ask_room(thread, asked).await,
                None => Err(NO_SANDBOX.to_owned().into()),
            }
        })
    }

    fn rooms_awake(&self) -> Vec<ThreadId> {
        let all = self.in_rooms().into_iter();
        all.filter(|(_, runners)| runners.is_running())
            .map(|(thread, _)| thread)
            .collect()
    }

    fn rest_room(&self, thread: ThreadId) -> Reply<'_, bool> {
        Box::pin(async move {
            match self.rooms.room_of(thread)? {
                Some(_) => Ok(self.runners_of(thread)?.rests().await),
                None => Ok(false),
            }
        })
    }

    fn end_room(&self, thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async move {
            let runners = self.in_rooms.lock().unwrap().remove(&thread);
            if let Some(runners) = runners {
                runners.end_all().await?;
            }
            if let Some(room) = self.rooms.room_of(thread)? {
                room.clears().await?;
            }
            self.rooms.leaves(thread);
            Ok(())
        })
    }

    fn stop_server(&self, thread: ThreadId, port: u16) -> Reply<'_, ()> {
        Box::pin(async move { self.of(thread)?.stop_server(thread, port).await })
    }

    fn runners(&self) -> Vec<u32> {
        let all = self.all().into_iter();
        all.flat_map(|runners| runners.runtime().runners())
            .collect()
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async move {
            let mut all = self.on_host.runtime().uses().await?;
            for (thread, runners) in self.in_rooms() {
                let Ok(mut its) = runners.runtime().uses().await else {
                    continue;
                };
                its.keep_only(|one| one == thread);
                all.or_what_another_saw(its);
            }
            Ok(all)
        })
    }

    fn ack(&self, run_id: &str, seq: u64) {
        for runners in self.all() {
            runners.runtime().ack(run_id, seq);
        }
    }

    fn ack_script(&self, script_id: &str) {
        for runners in self.all() {
            runners.runtime().ack_script(script_id);
        }
    }

    fn is_runner_old(&self, runner_id: &str) -> bool {
        let mut all = self.all().into_iter();
        all.any(|it| it.runtime().is_runner_old(runner_id))
    }

    fn using_paths(&self) -> Vec<PathBuf> {
        let all = self.all().into_iter();
        all.flat_map(|it| it.runtime().using_paths()).collect()
    }

    fn open_harnesses(&self) -> BTreeSet<Harness> {
        let all = self.all().into_iter();
        all.flat_map(|it| it.runtime().open_harnesses()).collect()
    }

    fn set_tokens(&self, tokens: BTreeMap<String, String>) {
        self.on_host.runtime().set_tokens(tokens);
    }

    fn start_local_server(&self, spec: LocalServerSpec) -> Reply<'_, StartedLocalServer, Refusal> {
        Box::pin(async move {
            let mut spec = spec;
            let with = with_its_thread(&spec.slot);
            self.finds_programs(with, spec.environment.get_mut(PATH))
                .map_err(Refusal::from)?;
            let its = self.named(&spec.slot).map_err(Refusal::from)?;
            its.start_local_server(spec).await
        })
    }

    fn local_server_request<'a>(
        &'a self,
        slot: &'a str,
        method: &'a str,
        params: Value,
    ) -> Reply<'a, Value, Refusal> {
        Box::pin(async move {
            let its = self.named(slot).map_err(Refusal::from)?;
            its.local_server_request(slot, method, params).await
        })
    }

    fn local_server_list_tools<'a>(&'a self, slot: &'a str) -> Reply<'a, Vec<Value>, Refusal> {
        Box::pin(async move {
            let its = self.named(slot).map_err(Refusal::from)?;
            its.local_server_list_tools(slot).await
        })
    }

    fn local_server_is_closed(&self, slot: &str) -> bool {
        self.named(slot)
            .map_or(true, |its| its.local_server_is_closed(slot))
    }

    fn local_server_tools_changed(&self, slot: &str) -> bool {
        self.named(slot)
            .is_ok_and(|its| its.local_server_tools_changed(slot))
    }

    fn stop_local_server<'a>(&'a self, slot: &'a str) -> Reply<'a, ()> {
        Box::pin(async move { self.named(slot)?.stop_local_server(slot).await })
    }

    fn stop_thread_servers(&self, thread: ThreadId) -> Reply<'_, ()> {
        Box::pin(async move {
            for its in self.all_of(thread)? {
                its.stop_thread_servers(thread).await?;
            }
            Ok(())
        })
    }

    fn see_screens(&self, thread: ThreadId, after: u64) -> Reply<'_, Open> {
        Box::pin(async move {
            let at = self.on_host.screens_news().after(thread, after).await;
            let all = self.screens_of(thread)?;
            Ok(Open { at, all })
        })
    }

    fn all_screens(&self) -> BTreeMap<ThreadId, BTreeSet<ScreenRef>> {
        let mut all = self.on_host.runtime().all_screens();
        all.retain(|thread, _| self.runners_of(*thread).is_ok());
        for (thread, its) in self.in_rooms() {
            let now = self.runners_of(thread);
            if !now.is_ok_and(|now| Arc::ptr_eq(&now, &its)) {
                continue;
            }
            let open = its.runtime().all_screens().remove(&thread);
            let mut open = open.unwrap_or_default();
            open.retain(|screen| serves_from_a_room(&its, &self.on_host, thread, &screen.by));
            all.entry(thread).or_default().extend(open);
        }
        all
    }

    fn screens_change(&self) -> Option<watch::Receiver<()>> {
        Some(self.on_host.screens_news().change())
    }

    fn has_screen(&self, thread: ThreadId, by: &str, id: &str) -> bool {
        self.with_screen(thread, by)
            .is_ok_and(|its| its.has_screen(thread, by, id))
    }

    fn follow_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        takes: Takes,
    ) -> Reply<'a, ScreenStream> {
        Box::pin(async move {
            let its = self.with_screen(thread, by)?;
            its.follow_screen(thread, by, id, takes).await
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
            let its = self.with_screen(thread, by)?;
            its.drew_screen(thread, by, id, drew).await
        })
    }

    fn look_at_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
    ) -> Reply<'a, Option<Bytes>> {
        Box::pin(async move {
            let its = self.with_screen(thread, by)?;
            its.look_at_screen(thread, by, id).await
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
            let its = self.with_screen(thread, by)?;
            its.use_screen(thread, by, id, inputs, in_turn).await
        })
    }

    fn start_terminal(&self, spec: TerminalSpec) -> Reply<'_, ()> {
        Box::pin(async move {
            let mut spec = spec;
            self.finds_programs(with_its_thread(&spec.id), spec.environment.get_mut(PATH))?;
            self.named(&spec.id)?.start_terminal(spec).await
        })
    }

    fn is_terminal_open(&self, id: &str) -> bool {
        self.named(id).is_ok_and(|its| its.is_terminal_open(id))
    }

    fn has_terminal_succeeded(&self, id: &str) -> bool {
        self.named(id)
            .is_ok_and(|its| its.has_terminal_succeeded(id))
    }

    fn take_terminal_success(&self, id: &str) -> bool {
        self.named(id)
            .is_ok_and(|its| its.take_terminal_success(id))
    }

    fn replay_terminal<'a>(&'a self, id: &'a str) -> Reply<'a, Option<Replay>> {
        Box::pin(async move { self.named(id)?.replay_terminal(id).await })
    }

    fn write_terminal<'a>(&'a self, id: &'a str, bytes: Vec<u8>) -> Reply<'a, ()> {
        Box::pin(async move { self.named(id)?.write_terminal(id, bytes).await })
    }

    fn resize_terminal(&self, id: &str, rows: u16, columns: u16) {
        if let Ok(its) = self.named(id) {
            its.resize_terminal(id, rows, columns);
        }
    }

    fn close_terminal(&self, id: &str) {
        if let Ok(its) = self.named(id) {
            its.close_terminal(id);
        }
    }

    fn terminal_output(&self) -> Option<broadcast::Receiver<(String, u64, Bytes)>> {
        Some(self.terminal_output.subscribe())
    }

    fn screen_used(&self) -> Work<Used> {
        let used = self.used.clone();
        Box::pin(async move {
            match used.lock().await.recv().await {
                Some(used) => used,
                None => std::future::pending().await,
            }
        })
    }

    fn extension_works(&self) -> Work<(String, Works)> {
        self.on_host.runtime().extension_works()
    }
}

#[cfg(test)]
mod tests;
