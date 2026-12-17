use crate::{
    adapter::{Agent, Launch, Launcher, Output, Running},
    aside::Aside,
    log_error, now_ms,
    panics::{Panics, panicked},
    processes,
    store::{Local, Store, StoreError},
    traced::Traced,
    worktree::{self, GitError, Unsaved},
};
use meh_link::shared::Setup;
use meh_proto::{
    content::Block,
    event::{
        Archived, Event, EventKind, Live, ModelChoice, PrState, Step, StepKind, StepStatus,
        TurnEnd, Usage, Wait, WaitEnd,
    },
    gist,
    id::{BlobId, DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId, WaitId},
    quota::Reading,
    thread::Summary,
    words,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::{OwnedSemaphorePermit, Semaphore, SemaphorePermit, broadcast, mpsc, oneshot},
};
use tracing::Instrument;

#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("{0}")]
    Agent(String),
    #[error("nothing is running")]
    NotRunning,
    #[error("that question was already answered or withdrawn")]
    NoQuestion,
    #[error("a message can't be empty")]
    Empty,
    #[error("this thread has stopped")]
    Gone,
    #[error("ask one question at a time: the last one hasn't been answered yet")]
    AlreadyAsking,
    #[error("the agent has already taken that message")]
    Taken,
    #[error("this thread is already waiting for {MOST_WAITS} things")]
    TooManyWaits,
    #[error("it isn't waiting for that anymore")]
    NoWait,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl From<tokio::task::JoinError> for WorkerError {
    fn from(_: tokio::task::JoinError) -> Self {
        Self::Gone
    }
}

type Result<T> = std::result::Result<T, WorkerError>;

const MOST_WAKES: u32 = 3;
const MOST_WAITS: usize = 8;
const CLOSES_WITHIN: Duration = Duration::from_secs(10);
const SETUP_LIMIT: Duration = Duration::from_secs(30 * 60);
const CLEANUP_LIMIT: Duration = Duration::from_secs(5 * 60);
const CLEAN_AGAIN_MS: u64 = 24 * 60 * 60 * 1000;
const LAST_WORDS: Duration = Duration::from_secs(1);
const MOST_SAID: usize = 64 * 1024;
const WRITE_AGAIN: Duration = Duration::from_secs(5);
const NOTHING_FOR_YOU: &str = "Nothing for you.";
const NOBODY_ASKED: &str = "The person didn't ask for this turn. If there's nothing in it for them, \
                            end with only \"Nothing for you.\"";

#[derive(Clone, Debug)]
pub enum Update {
    Event {
        thread: ThreadId,
        project: ProjectId,
        event: Event,
        summary: Box<Summary>,
    },
    Live {
        thread: ThreadId,
        live: Live,
    },
    Quota {
        profile: ProfileId,
        readings: Vec<Reading>,
    },
    SignIn {
        profile: ProfileId,
        works: bool,
    },
    WaitsForYou {
        thread: ThreadId,
        text: String,
    },
    Gone {
        thread: ThreadId,
    },
}

pub struct NewThread {
    pub id: ThreadId,
    pub title: Option<String>,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub repo: PathBuf,
    pub root: PathBuf,
    pub from: String,
    pub parent: Option<ThreadId>,
    pub content: Vec<Block>,
    pub device: Option<DeviceId>,
    pub setup: Setup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleanup {
    Removed,
    Kept,
}

enum Command {
    Send {
        content: Vec<Block>,
        device: Option<DeviceId>,
        traceparent: Option<String>,
    },
    Edit {
        message: MessageId,
        content: Vec<Block>,
    },
    Remove(MessageId),
    ToolDone,
    Interrupt,
    Answer {
        question: QuestionId,
        answer: String,
        device: DeviceId,
    },
    Choose(ModelChoice),
    Rename(String),
    Suggest(String),
    Wake(String),
    Wait(Wait),
    WaitsOver(Vec<Over>),
    CancelWait(WaitId),
    StopTask(String),
    DontResume,
    SignedIn,
    Ask {
        question: String,
        choices: Vec<String>,
        pick: Option<usize>,
    },
    Record(EventKind),
    Note(String),
    Context {
        from: String,
        text: String,
    },
    Pin(bool),
    Archive(Archived),
    Restore,
    Clean {
        cleanup: Option<String>,
        merged_at: Option<String>,
        done: oneshot::Sender<Result<Cleanup>>,
    },
    Forget,
    Delete,
    Quit,
}

pub struct Over {
    pub id: WaitId,
    pub end: WaitEnd,
    pub note: String,
    pub detail: String,
}

struct Queued {
    content: Vec<Block>,
    waiting: Vec<MessageId>,
    last: u64,
    from_a_person: bool,
}

fn texts(content: &[Block]) -> impl Iterator<Item = String> {
    content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.clone()),
        _ => None,
    })
}

fn sentence(error: &str) -> String {
    let mut letters = error.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    let end = error.ends_with(char::is_alphanumeric).then_some('.');
    first.into_iter().chain(letters).chain(end).collect()
}

fn cut_off() -> TurnEnd {
    TurnEnd::Failed {
        error: "meh stopped while this was running.".to_owned(),
    }
}

fn crashed() -> TurnEnd {
    TurnEnd::Failed {
        error: "Something went wrong in meh while this was running.".to_owned(),
    }
}

type Ask = (Command, oneshot::Sender<Result<()>>);

struct Shared {
    store: Aside<Store>,
    slots: Arc<Semaphore>,
    most: u32,
    line: Arc<AtomicU32>,
    name: Mutex<String>,
    launcher: Arc<dyn Launcher>,
    updates: broadcast::Sender<Update>,
    traces: Mutex<HashMap<ThreadId, String>>,
    signed_out: Mutex<HashSet<ProfileId>>,
}

impl Shared {
    fn trace(&self, thread: ThreadId, traceparent: Option<String>) {
        let mut traces = self.traces.lock().unwrap();
        match traceparent {
            Some(traceparent) => traces.insert(thread, traceparent),
            None => traces.remove(&thread),
        };
    }

    fn actor(self: &Arc<Self>, thread: ThreadId) -> Result<Actor> {
        let (summary, local) = self
            .store
            .with(|store| Ok::<_, StoreError>((store.summary(thread)?, store.local(thread)?)))?;
        let summary = summary.ok_or(StoreError::NoThread)?;
        Ok(Actor {
            outlived: summary.question.is_some() && !summary.running,
            shared: self.clone(),
            thread,
            summary,
            local,
            agent: None,
            native: None,
            setup: None,
            cleaning: None,
            slot: None,
            waiting: None,
            traced: Traced::default(),
            tries_again: false,
            unwritten: VecDeque::new(),
            is_unsaved: false,
            out_of_room: false,
        })
    }

    async fn after_a_panic(self: &Arc<Self>, thread: ThreadId, goes_on: bool) -> Result<Actor> {
        processes::stop_soon(thread).await;
        self.trace(thread, None);
        let mut actor = self.actor(thread)?;
        if actor.summary.running {
            actor.record(EventKind::TurnFinished {
                end: crashed(),
                usage: Usage::default(),
            });
        }
        actor.cut_off_background("Something went wrong in meh while this ran in the background");
        if !goes_on {
            let text = "Something in this thread keeps going wrong in meh, so it's stopped until \
                        meh restarts.";
            actor.record(EventKind::Note { text: text.into() });
        }
        Ok(actor)
    }

    async fn run(self: Arc<Self>, mut actor: Actor, commands: mpsc::UnboundedReceiver<Ask>) {
        let thread = actor.thread;
        let commands = Arc::new(tokio::sync::Mutex::new(commands));
        let mut panics = Panics::default();
        loop {
            let commands = commands.clone();
            let running = tokio::spawn(async move { actor.run(&mut *commands.lock().await).await });
            if !panicked(running).await || self.store.is_poisoned() {
                return;
            }
            let goes_on = panics.can_go_on();
            tracing::warn!("gen_ai.conversation.id" = %thread, goes_on, "a thread crashed");
            match self.after_a_panic(thread, goes_on).await {
                Ok(again) if goes_on => actor = again,
                Ok(_) => return,
                Err(error) => {
                    tracing::error!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "couldn't start a thread again");
                    return;
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Worker {
    shared: Arc<Shared>,
    threads: Arc<Mutex<HashMap<ThreadId, mpsc::UnboundedSender<Ask>>>>,
}

impl Worker {
    pub fn start(store: Store, launcher: Arc<dyn Launcher>) -> Result<Self> {
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        Self::start_with(store, launcher, cores.clamp(4, 16))
    }

    pub fn start_with(store: Store, launcher: Arc<dyn Launcher>, most: usize) -> Result<Self> {
        let (updates, _) = broadcast::channel(1024);
        let threads = store.all()?;
        let most = u32::try_from(most.max(1)).unwrap_or(1);
        let slots = Arc::new(Semaphore::new(most as usize));
        let shared = Arc::new(Shared {
            store: Aside::new(store),
            slots,
            most,
            line: Arc::default(),
            name: Mutex::new("this device".to_owned()),
            launcher,
            updates,
            traces: Mutex::default(),
            signed_out: Mutex::default(),
        });
        let worker = Self {
            shared,
            threads: Arc::default(),
        };
        for thread in threads.into_keys() {
            let mut actor = worker.shared.actor(thread)?;
            if actor.summary.running {
                actor.record(EventKind::TurnFinished {
                    end: cut_off(),
                    usage: Usage::default(),
                });
            }
            actor.cut_off_background("mehd restarted while this ran in the background");
            worker.run(thread, actor);
        }
        Ok(worker)
    }

    pub fn set_name(&self, name: String) {
        *self.shared.name.lock().unwrap() = name;
    }

    pub fn hold_turns(&self) -> bool {
        let slots = self.shared.slots.try_acquire_many(self.shared.most);
        if slots.map(SemaphorePermit::forget).is_err() {
            return false;
        }
        let is_busy = self.runs_in_the_background();
        if is_busy {
            self.let_turns();
        }
        !is_busy
    }

    fn runs_in_the_background(&self) -> bool {
        let all = log_error("couldn't look for what's in the background", self.all());
        let all = all.unwrap_or_default();
        all.values()
            .any(|(_, summary)| !summary.background.is_empty())
    }

    pub fn let_turns(&self) {
        self.shared.slots.add_permits(self.shared.most as usize);
    }

    pub fn is_broken(&self) -> bool {
        self.shared.store.is_poisoned()
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        self.threads.lock().unwrap().keys().copied().collect()
    }

    pub async fn stop(&self) {
        let threads: Vec<_> = self.threads.lock().unwrap().values().cloned().collect();
        let mut stopping = vec![];
        for thread in threads {
            let (reply, wait) = oneshot::channel();
            let _ = thread.send((Command::Quit, reply));
            stopping.push(wait);
        }
        for wait in stopping {
            let _ = wait.await;
        }
    }

    pub fn traceparent(&self, thread: ThreadId) -> Option<String> {
        self.shared.traces.lock().unwrap().get(&thread).cloned()
    }

    pub fn updates(&self) -> broadcast::Receiver<Update> {
        self.shared.updates.subscribe()
    }

    pub fn after(&self, thread: ThreadId, after: u64, limit: usize) -> Result<Vec<Event>> {
        Ok(self
            .shared
            .store
            .with(|store| store.after(thread, after, limit))?)
    }

    pub fn summary(&self, thread: ThreadId) -> Result<Summary> {
        let summary = self.shared.store.with(|store| store.summary(thread))?;
        Ok(summary.ok_or(StoreError::NoThread)?)
    }

    pub fn all(&self) -> Result<BTreeMap<ThreadId, (ProjectId, Summary)>> {
        Ok(self.shared.store.with(|store| store.all())?)
    }

    pub fn projects(&self) -> Result<BTreeSet<ProjectId>> {
        Ok(self.shared.store.with(|store| store.projects())?)
    }

    pub fn move_threads(&self, from: ProjectId, to: ProjectId) -> Result<()> {
        Ok(self
            .shared
            .store
            .with(|store| store.move_threads(from, to))?)
    }

    pub fn project(&self, thread: ThreadId) -> Result<ProjectId> {
        Ok(self.shared.store.with(|store| store.project(thread))?)
    }

    pub fn local(&self, thread: ThreadId) -> Result<Local> {
        Ok(self.shared.store.with(|store| store.local(thread))?)
    }

    pub fn last_message(&self, thread: ThreadId) -> Result<Option<String>> {
        Ok(self.shared.store.with(|store| store.last_message(thread))?)
    }

    pub fn had_nothing_for_you(&self, thread: ThreadId) -> Result<bool> {
        let said = self.shared.store.with(|store| {
            let was_woken = store.local(thread)?.wakes > 0;
            was_woken.then(|| store.last_answer(thread)).transpose()
        })?;
        let Some(said) = said else {
            return Ok(false);
        };
        let letters = |text: &str| {
            text.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        };
        Ok(said.is_none_or(|said| letters(&said) == letters(NOTHING_FOR_YOU)))
    }

    pub fn turns(&self, thread: ThreadId) -> Result<Vec<(u64, Usage)>> {
        Ok(self.shared.store.with(|store| store.turns(thread))?)
    }

    pub fn blob(&self, thread: ThreadId, blob: BlobId) -> Result<Option<(String, Vec<u8>)>> {
        Ok(self.shared.store.with(|store| store.blob(blob, thread))?)
    }

    pub fn setting<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        Ok(self.shared.store.with(|store| store.setting(key))?)
    }

    pub fn set_setting(&self, key: &str, value: &impl serde::Serialize) -> Result<()> {
        Ok(self
            .shared
            .store
            .with(|store| store.set_setting(key, value))?)
    }

    pub async fn create(&self, new: NewThread) -> Result<ThreadId> {
        if new.content.is_empty() {
            return Err(WorkerError::Empty);
        }
        let thread = new.id;
        if self.summary(thread).is_ok() {
            return Ok(thread);
        }
        let title = new.title.filter(|title| !title.trim().is_empty());
        let titled = title.is_some();
        let title = title.unwrap_or_else(|| gist::title(&new.content));
        let (repo, root, from, name) = (new.repo.clone(), new.root, new.from, title.clone());
        let tree =
            meh_telemetry::blocking(move || worktree::create(&repo, &root, &name, &from)).await??;

        let (profile, choice, parent) = (new.profile, new.choice, new.parent);
        let kind = EventKind::Created {
            title,
            profile,
            choice,
            parent,
        };
        let setup = Some(new.setup).filter(|setup| *setup != Setup::default());
        let (repo, port) = (new.repo, free_port());
        let local = Local {
            repo,
            worktree: tree,
            delivered: 1,
            setup,
            port,
            titled,
            ..Local::default()
        };
        let (event, summary) = self
            .shared
            .store
            .with(|store| store.create(thread, new.project, now_ms(), kind, &local))?;
        let summary = Box::new(summary);
        let project = new.project;
        let _ = self.shared.updates.send(Update::Event {
            thread,
            project,
            event,
            summary,
        });
        self.run(thread, self.shared.actor(thread)?);
        self.send(thread, new.content, new.device).await?;
        Ok(thread)
    }

    pub async fn send(
        &self,
        thread: ThreadId,
        content: Vec<Block>,
        device: Option<DeviceId>,
    ) -> Result<()> {
        let command = Command::Send {
            content,
            device,
            traceparent: meh_telemetry::here(),
        };
        self.ask(thread, command).await
    }

    pub async fn edit(
        &self,
        thread: ThreadId,
        message: MessageId,
        content: Vec<Block>,
    ) -> Result<()> {
        self.ask(thread, Command::Edit { message, content }).await
    }

    pub async fn remove(&self, thread: ThreadId, message: MessageId) -> Result<()> {
        self.ask(thread, Command::Remove(message)).await
    }

    pub async fn tool_done(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::ToolDone).await
    }

    pub async fn interrupt(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Interrupt).await
    }

    pub async fn answer(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        device: DeviceId,
    ) -> Result<()> {
        self.ask(
            thread,
            Command::Answer {
                question,
                answer,
                device,
            },
        )
        .await
    }

    pub async fn choose(&self, thread: ThreadId, choice: ModelChoice) -> Result<()> {
        self.ask(thread, Command::Choose(choice)).await
    }

    pub async fn rename(&self, thread: ThreadId, title: String) -> Result<()> {
        self.ask(thread, Command::Rename(title)).await
    }

    pub async fn suggest_title(&self, thread: ThreadId, title: String) -> Result<()> {
        self.ask(thread, Command::Suggest(title)).await
    }

    pub async fn wake(&self, thread: ThreadId, why: String) -> Result<()> {
        self.ask(thread, Command::Wake(why)).await
    }

    pub async fn wait(&self, thread: ThreadId, wait: Wait) -> Result<()> {
        self.ask(thread, Command::Wait(wait)).await
    }

    pub async fn waits_over(&self, thread: ThreadId, over: Vec<Over>) -> Result<()> {
        self.ask(thread, Command::WaitsOver(over)).await
    }

    pub async fn cancel_wait(&self, thread: ThreadId, wait: WaitId) -> Result<()> {
        self.ask(thread, Command::CancelWait(wait)).await
    }

    pub async fn stop_task(&self, thread: ThreadId, task: String) -> Result<()> {
        self.ask(thread, Command::StopTask(task)).await
    }

    pub async fn dont_resume(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::DontResume).await
    }

    pub fn signed_in(&self, profiles: BTreeSet<ProfileId>) {
        let mut out = self.shared.signed_out.lock().unwrap();
        out.retain(|profile| !profiles.contains(profile));
        drop(out);
        let waits =
            |summary: &Summary| summary.sign_in.is_some() && profiles.contains(&summary.profile);
        let all = self.all().unwrap_or_default().into_iter();
        let waiting = all.filter(|(_, (_, summary))| waits(summary));
        let waiting: Vec<_> = waiting.map(|(thread, _)| thread).collect();
        if waiting.is_empty() {
            return;
        }
        let worker = self.clone();
        tokio::spawn(async move {
            for thread in waiting {
                if let Err(error) = worker.ask(thread, Command::SignedIn).await {
                    tracing::error!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "couldn't pick a thread up again");
                }
            }
        });
    }

    pub async fn ask_user(
        &self,
        thread: ThreadId,
        question: String,
        choices: Vec<String>,
        pick: Option<usize>,
    ) -> Result<()> {
        let ask = Command::Ask {
            question,
            choices,
            pick,
        };
        self.ask(thread, ask).await
    }

    pub async fn record(&self, thread: ThreadId, kind: EventKind) -> Result<()> {
        self.ask(thread, Command::Record(kind)).await
    }

    pub async fn note(&self, thread: ThreadId, text: String) -> Result<()> {
        self.ask(thread, Command::Note(text)).await
    }

    pub async fn set_context(&self, thread: ThreadId, from: String, text: String) -> Result<()> {
        self.ask(thread, Command::Context { from, text }).await
    }

    pub async fn pin(&self, thread: ThreadId, pinned: bool) -> Result<()> {
        self.ask(thread, Command::Pin(pinned)).await
    }

    pub async fn archive(&self, thread: ThreadId, why: Archived) -> Result<()> {
        self.ask(thread, Command::Archive(why)).await
    }

    pub async fn restore(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Restore).await
    }

    pub async fn clean(
        &self,
        thread: ThreadId,
        cleanup: Option<String>,
        merged_at: Option<String>,
    ) -> Result<Cleanup> {
        let (done, result) = oneshot::channel();
        let clean = Command::Clean {
            cleanup,
            merged_at,
            done,
        };
        self.ask(thread, clean).await?;
        result.await.map_err(|_| WorkerError::Gone)?
    }

    pub async fn forget_folder(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Forget).await
    }

    pub async fn delete(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Delete).await?;
        self.threads.lock().unwrap().remove(&thread);
        Ok(())
    }

    async fn ask(&self, thread: ThreadId, command: Command) -> Result<()> {
        let sender = self.threads.lock().unwrap().get(&thread).cloned();
        let (reply, wait) = oneshot::channel();
        sender
            .ok_or(StoreError::NoThread)?
            .send((command, reply))
            .map_err(|_| WorkerError::Gone)?;
        wait.await.map_err(|_| WorkerError::Gone)?
    }

    fn run(&self, thread: ThreadId, actor: Actor) {
        let (sender, commands) = mpsc::unbounded_channel();
        self.threads.lock().unwrap().insert(thread, sender);
        tokio::spawn(self.shared.clone().run(actor, commands));
    }
}

type WaitingForSlot = Pin<Box<dyn Future<Output = Option<OwnedSemaphorePermit>> + Send>>;

type SettingUp = Pin<Box<dyn Future<Output = std::result::Result<(), String>> + Send>>;

struct Cleaning {
    script: String,
    running: SettingUp,
    merged_at: Option<String>,
    done: oneshot::Sender<Result<Cleanup>>,
}

struct Actor {
    shared: Arc<Shared>,
    thread: ThreadId,
    summary: Summary,
    local: Local,
    agent: Option<(Box<dyn Agent>, mpsc::UnboundedReceiver<Output>)>,
    native: Option<QuestionId>,
    outlived: bool,
    setup: Option<SettingUp>,
    cleaning: Option<Cleaning>,
    slot: Option<OwnedSemaphorePermit>,
    waiting: Option<WaitingForSlot>,
    traced: Traced,
    tries_again: bool,
    unwritten: VecDeque<(u64, EventKind)>,
    is_unsaved: bool,
    out_of_room: bool,
}

impl Actor {
    async fn run(mut self, commands: &mut mpsc::UnboundedReceiver<Ask>) {
        self.deliver().await;
        loop {
            self.stop_if_full().await;
            let is_behind = !self.unwritten.is_empty() || self.is_unsaved;
            let resume = self.resume_in().filter(|_| !is_behind);
            tokio::select! {
                command = commands.recv() => {
                    let Some((command, reply)) = command else { return };
                    if matches!(command, Command::Send { .. } | Command::Restore | Command::Delete | Command::Quit) {
                        self.stop_cleaning().await;
                    }
                    if matches!(command, Command::Delete) {
                        let _ = reply.send(self.delete().await);
                        return;
                    }
                    if matches!(command, Command::Quit) {
                        if self.summary.running {
                            self.stop(cut_off()).await;
                        }
                        let _ = reply.send(Ok(()));
                        return;
                    }
                    if matches!(command, Command::Ask { .. } | Command::Record(_)) {
                        self.catch_up().await;
                    }
                    let result = self.command(command).await;
                    let _ = reply.send(result);
                    self.deliver().await;
                }
                output = next_output(&mut self.agent) => self.output(output).await,
                () = sleep(resume), if resume.is_some() => self.resume(self.why_now()).await,
                () = tokio::time::sleep(WRITE_AGAIN), if is_behind => {
                    if self.write_rest().is_ok() {
                        self.deliver().await;
                    }
                }
                result = finished(self.setup.as_mut()) => {
                    self.set_up(result);
                    self.deliver().await;
                }
                result = finished(self.cleaning.as_mut().map(|it| &mut it.running)) => self.cleaned_up(result).await,
                slot = turn_came(&mut self.waiting) => {
                    (self.slot, self.waiting) = (slot, None);
                    self.deliver().await;
                }
            }
        }
    }

    fn log(&mut self, kind: EventKind) -> Result<u64> {
        self.write_rest()?;
        let (thread, at_ms) = (self.thread, now_ms());
        let written = self
            .shared
            .store
            .with(|store| store.append(thread, at_ms, kind))?;
        Ok(self.logged(written))
    }

    fn write_rest(&mut self) -> std::result::Result<(), StoreError> {
        let thread = self.thread;
        while let Some((at_ms, kind)) = self.unwritten.front().cloned() {
            let written = self.shared.store.with(|store| {
                store.at_all_costs(|store| store.append(thread, at_ms, kind.clone()))
            });
            match written {
                Err(error) if error.may_pass() => return Err(error),
                Err(error) => self.couldnt_log(&error),
                Ok(written) => drop(self.logged(written)),
            }
            self.unwritten.pop_front();
        }
        if self.is_unsaved {
            self.save();
        }
        Ok(())
    }

    fn at_all_costs<T>(
        &mut self,
        write: impl Fn(&mut Store) -> std::result::Result<T, StoreError>,
    ) -> std::result::Result<T, StoreError> {
        let store = &self.shared.store;
        match store.with(|store| write(store)) {
            Err(StoreError::Full) => {
                self.out_of_room = true;
                store.with(|store| store.at_all_costs(write))
            }
            written => written,
        }
    }

    async fn stop_if_full(&mut self) {
        let has_ended = self
            .unwritten
            .iter()
            .any(|(_, kind)| matches!(kind, EventKind::TurnFinished { .. }));
        if !std::mem::take(&mut self.out_of_room) || has_ended {
            return;
        }
        let queued = self.queued().ok().flatten();
        let was_running = self.summary.running;
        if !was_running && queued.is_none() && self.local.nudge.is_none() {
            return;
        }
        self.hold(queued.as_ref());
        let name = self.shared.name.lock().unwrap().clone();
        let error = format!(
            "The disk on {name} is full. Make some room there, then send a message to go on."
        );
        self.stop(TurnEnd::Failed {
            error: error.clone(),
        })
        .await;
        if !was_running {
            self.fail(error);
        }
        self.out_of_room = false;
    }

    fn logged(&mut self, (event, summary): (Event, Summary)) -> u64 {
        let seq = event.seq;
        self.summary = summary.clone();
        if event.kind == EventKind::TurnStarted {
            self.begin_trace(&[]);
            if self.slot.is_none() {
                self.slot = self.shared.slots.clone().try_acquire_owned().ok();
            }
        }
        if matches!(event.kind, EventKind::Asked { .. }) {
            self.outlived = false;
        }
        self.traced.saw(&event.kind);
        self.shared.trace(self.thread, self.traced.here());
        if matches!(
            event.kind,
            EventKind::TurnFinished { .. } | EventKind::Paused { .. }
        ) {
            self.slot = None;
        }
        let summary = Box::new(summary);
        let thread = self.thread;
        match self.shared.store.with(|store| store.project(thread)) {
            Ok(project) => {
                let _ = self.shared.updates.send(Update::Event {
                    thread,
                    project,
                    event,
                    summary,
                });
            }
            Err(error) => self.couldnt_log(&error),
        }
        seq
    }

    async fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Send {
                content,
                device,
                traceparent,
            } => {
                if content.is_empty() {
                    return Err(WorkerError::Empty);
                }
                self.traced.asked_by(traceparent);
                let needs_sign_in = self.summary.sign_in.is_some();
                if device.is_some() && (needs_sign_in || self.summary.goes_on_when_told()) {
                    self.log(EventKind::Resumed)?;
                    self.tries_again |= needs_sign_in;
                }
                let id = MessageId::made_at(now_ms());
                let queued = self.summary.running
                    || self.summary.paused_until_ms.is_some()
                    || self.summary.sign_in.is_some()
                    || self.waiting.is_some();
                if device.is_none() && !queued && self.local.wakes >= MOST_WAKES {
                    let said = texts(&content).collect::<Vec<_>>().join("\n\n");
                    self.wake(said.clone(), &said);
                    return Ok(());
                }
                self.log(EventKind::UserMessage {
                    id,
                    content,
                    device,
                    queued,
                })?;
                if device.is_some() {
                    self.local.wakes = 0;
                }
            }
            Command::Edit { message, content } => {
                if content.is_empty() {
                    return Err(WorkerError::Empty);
                }
                self.still_queued(message)?;
                let id = message;
                self.log(EventKind::MessageEdited { id, content })?;
            }
            Command::Remove(id) => {
                self.still_queued(id)?;
                self.log(EventKind::MessageRemoved { id })?;
            }
            Command::ToolDone => self.hand_over(true).await,
            Command::Interrupt if self.setup.is_some() => {
                let queued = self.queued()?;
                self.hold(queued.as_ref());
                self.stop(TurnEnd::Interrupted).await;
            }
            Command::Interrupt if !self.summary.running && self.summary.is_busy() => {
                self.stop_background().await;
            }
            Command::Interrupt => {
                self.write_rest()?;
                let Some((agent, _)) = self.agent.as_ref().filter(|_| self.summary.running) else {
                    return Err(WorkerError::NotRunning);
                };
                agent.interrupt().await.map_err(WorkerError::Agent)?;
            }
            Command::Answer {
                question,
                answer,
                device,
            } => {
                if self.summary.question != Some(question) {
                    return Err(WorkerError::NoQuestion);
                }
                let native = self.native.take() == Some(question) && !self.outlived;
                if native {
                    let (agent, _) = self.agent.as_ref().ok_or(WorkerError::NoQuestion)?;
                    agent
                        .answer(question, &answer)
                        .map_err(WorkerError::Agent)?;
                } else {
                    let asked = self
                        .shared
                        .store
                        .with(|store| store.question(self.thread))?;
                    let asked = asked.unwrap_or_default();
                    self.nudge(format!(
                        "The person answered your question \"{asked}\": {answer}"
                    ));
                    self.local.wakes = 0;
                    self.local.next_turn_is_free = true;
                    self.save();
                }
                self.log(EventKind::Answered {
                    id: question,
                    answer,
                    device,
                })?;
            }
            Command::Choose(choice) if choice != self.summary.choice => {
                self.log(EventKind::ModelChanged { choice })?;
            }
            Command::Choose(_) => {}
            Command::Rename(title) => {
                let title = title.trim().to_owned();
                if title.is_empty() {
                    return Err(WorkerError::Empty);
                }
                self.log(EventKind::Renamed { title })?;
                self.local.titled = true;
                self.save();
            }
            Command::Suggest(title) => {
                if !self.local.titled {
                    self.local.titled = true;
                    self.save();
                    if title != self.summary.title {
                        self.log(EventKind::Renamed { title })?;
                    }
                }
            }
            Command::Wake(why) => self.wake(why.clone(), &why),
            Command::Wait(wait) => {
                if self.summary.waits.len() >= MOST_WAITS {
                    return Err(WorkerError::TooManyWaits);
                }
                self.log(EventKind::Waiting(wait))?;
            }
            Command::WaitsOver(mut over) => {
                over.retain(|over| self.summary.waits.iter().any(|wait| wait.id == over.id));
                let (mut notes, mut details) = (vec![], vec![]);
                for Over {
                    id,
                    end,
                    note,
                    detail,
                } in over
                {
                    let kind = EventKind::WaitOver {
                        id,
                        end,
                        note: note.clone(),
                    };
                    self.log(kind)?;
                    notes.push(note);
                    details.push(detail);
                }
                if !notes.is_empty() {
                    self.wake(details.join("\n\n"), &notes.join(" "));
                }
            }
            Command::CancelWait(id) => {
                let found = self.summary.waits.iter().find(|wait| wait.id == id);
                let text = &found.ok_or(WorkerError::NoWait)?.text;
                let note = format!("Stopped waiting for {text}.");
                self.local.notes.push(format!(
                    "The person doesn't want you to wait for {text} anymore."
                ));
                self.save();
                let end = WaitEnd::Cancelled;
                self.log(EventKind::WaitOver { id, end, note })?;
            }
            Command::StopTask(id) => {
                let found = self.summary.background.iter().find(|task| task.id == id);
                let subject = found.map(|task| task.subject.clone());
                let (Some(subject), Some((agent, _))) = (subject, self.agent.as_ref()) else {
                    return Err(WorkerError::NotRunning);
                };
                agent.stop_task(&id).await.map_err(WorkerError::Agent)?;
                let text = format!("Stopped this in the background: {subject}.");
                self.record(EventKind::Note { text });
            }
            Command::DontResume => {
                let Some(until_ms) = self.summary.paused_until_ms else {
                    return Err(WorkerError::NotRunning);
                };
                let window = String::new();
                self.log(EventKind::Paused {
                    window,
                    until_ms,
                    auto_resume: false,
                    tries_again: self.summary.tries_again,
                })?;
            }
            Command::SignedIn => {
                if self.summary.sign_in.is_some() {
                    self.tries_again = true;
                    self.resume("You're signed in again.").await;
                }
            }
            Command::Ask {
                question,
                choices,
                pick,
            } => {
                if self.summary.question.is_some() && !self.outlived {
                    return Err(WorkerError::AlreadyAsking);
                }
                let id = QuestionId::made_at(now_ms());
                self.log(EventKind::Asked {
                    id,
                    question,
                    choices,
                    pick,
                })?;
            }
            Command::Record(kind) => {
                self.log(kind)?;
            }
            Command::Note(text) => {
                self.local.notes.push(text);
                self.save();
            }
            Command::Context { from, text } => {
                self.local.contexts.insert(from, text);
                self.save();
            }
            Command::Pin(pinned) if pinned != self.summary.pinned => {
                self.log(EventKind::Pinned { pinned })?;
            }
            Command::Pin(_) => {}
            Command::Archive(why) if self.summary.archived.is_none() => {
                self.stop(TurnEnd::Interrupted).await;
                self.log(EventKind::Archived { why })?;
            }
            Command::Archive(_) => {}
            Command::Restore if self.summary.archived.is_some() => {
                self.unpack().await?;
                self.log(EventKind::Restored)?;
            }
            Command::Restore => {}
            Command::Clean {
                cleanup,
                merged_at,
                done,
            } => self.clean(cleanup, merged_at, done).await,
            Command::Forget => self.forget_folder().await?,
            Command::Delete | Command::Quit => unreachable!("handled by the loop, which they end"),
        }
        Ok(())
    }

    async fn stop(&mut self, end: TurnEnd) {
        if let Some((agent, _)) = self.agent.take()
            && self.summary.running
        {
            let _ = tokio::time::timeout(Duration::from_secs(5), agent.interrupt()).await;
        }
        self.setup = None;
        self.native = None;
        (self.slot, self.waiting) = (None, None);
        self.forget_background();
        if self.summary.running {
            self.record(EventKind::TurnFinished {
                end,
                usage: Usage::default(),
            });
        }
        processes::stop_soon(self.thread).await;
    }

    async fn stop_background(&mut self) {
        if let Some((agent, _)) = self.agent.take() {
            let stopped = tokio::time::timeout(CLOSES_WITHIN, agent.close()).await;
            if !matches!(stopped, Ok(Ok(()))) {
                tracing::warn!("gen_ai.conversation.id" = %self.thread, "an agent didn't close");
            }
        }
        self.cut_off_background("Stopped this in the background");
    }

    async fn delete(&mut self) -> Result<()> {
        self.stop(TurnEnd::Interrupted).await;
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        meh_telemetry::blocking(move || worktree::discard(&repo, &tree)).await??;
        if let Some(session) = self.local.session.clone() {
            let (launcher, profile) = (self.shared.launcher.clone(), self.summary.profile);
            meh_telemetry::blocking(move || launcher.forget(profile, &session)).await?;
        }
        self.shared.store.with(|store| store.delete(self.thread))?;
        let _ = self.shared.updates.send(Update::Gone {
            thread: self.thread,
        });
        Ok(())
    }

    async fn forget_folder(&mut self) -> Result<()> {
        if self.local.removed && !self.local.forgotten {
            let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
            meh_telemetry::blocking(move || worktree::forget(&repo, &tree)).await??;
            self.local.forgotten = true;
            self.save();
        }
        Ok(())
    }

    async fn clean(
        &mut self,
        cleanup: Option<String>,
        merged_at: Option<String>,
        done: oneshot::Sender<Result<Cleanup>>,
    ) {
        match self.can_clean(cleanup.as_deref()).await {
            Ok(None) => {}
            Ok(Some(cleanup)) => return drop(done.send(Ok(cleanup))),
            Err(error) => return drop(done.send(Err(error))),
        }
        self.stop(TurnEnd::Interrupted).await;
        let Some(script) = cleanup else {
            return drop(done.send(self.remove_folder(merged_at).await));
        };
        let (folder, thread, port) = (
            self.local.worktree.path.clone(),
            self.thread,
            self.local.port,
        );
        let runs = script.clone();
        self.cleaning = Some(Cleaning {
            script,
            running: Box::pin(async move {
                run_script(&runs, &folder, thread, port, CLEANUP_LIMIT).await
            }),
            merged_at,
            done,
        });
    }

    async fn can_clean(&mut self, cleanup: Option<&str>) -> Result<Option<Cleanup>> {
        if self.local.removed {
            return Ok(Some(Cleanup::Removed));
        }
        let failed = self.local.cleanup_failed.as_ref();
        let just_failed = failed.is_some_and(|(at_ms, script)| {
            cleanup == Some(script) && now_ms().saturating_sub(*at_ms) < CLEAN_AGAIN_MS
        });
        let is_used = self.summary.archived.is_none() || self.summary.running;
        if just_failed || is_used || self.cleaning.is_some() {
            return Ok(Some(Cleanup::Kept));
        }
        let (tree, merged) = (self.local.worktree.clone(), self.is_merged());
        let unsaved = meh_telemetry::blocking(move || worktree::unsaved(&tree)).await??;
        Ok((!nothing_lost(&unsaved, merged)).then_some(Cleanup::Kept))
    }

    async fn cleaned_up(&mut self, result: std::result::Result<(), String>) {
        let Some(cleaning) = self.cleaning.take() else {
            return;
        };
        processes::stop_soon(self.thread).await;
        let Err(error) = result else {
            self.local.cleanup_failed = None;
            let removed = self.remove_folder(cleaning.merged_at).await;
            return drop(cleaning.done.send(removed));
        };
        let before = self.local.cleanup_failed.take();
        if before.is_none_or(|(_, script)| script != cleaning.script) {
            self.record(EventKind::Note {
                text: format!(
                    "The project's cleanup script failed, so this thread's folder is still here. \
                     meh tries again once a day.\n{error}"
                ),
            });
        }
        self.local.cleanup_failed = Some((now_ms(), cleaning.script));
        self.save();
        let _ = cleaning.done.send(Ok(Cleanup::Kept));
    }

    async fn stop_cleaning(&mut self) {
        if let Some(cleaning) = self.cleaning.take() {
            drop(cleaning.running);
            processes::stop_soon(self.thread).await;
            let _ = cleaning.done.send(Ok(Cleanup::Kept));
        }
    }

    fn is_merged(&self) -> bool {
        let pr = self.summary.pr.as_ref();
        pr.is_some_and(|pr| pr.state == PrState::Merged)
    }

    async fn remove_folder(&mut self, merged_at: Option<String>) -> Result<Cleanup> {
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        let merged = self.is_merged();
        meh_telemetry::blocking(move || {
            if !nothing_lost(&worktree::unsaved(&tree)?, merged) {
                return Ok::<_, worktree::GitError>(Cleanup::Kept);
            }
            worktree::remove(&repo, &tree)?;
            if let Some(commit) = merged_at
                && let Err(error) = worktree::drop_branch_merged_at(&repo, &tree, &commit)
            {
                tracing::warn!("exception.message" = %error, "couldn't delete a merged branch");
            }
            Ok(Cleanup::Removed)
        })
        .await?
        .inspect(|cleanup| {
            if *cleanup == Cleanup::Removed {
                self.local.removed = true;
                self.save();
            }
        })
        .map_err(Into::into)
    }

    async fn unpack(&mut self) -> Result<()> {
        if self.local.removed {
            let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
            meh_telemetry::blocking(move || worktree::restore(&repo, &tree)).await??;
            (self.local.removed, self.local.forgotten) = (false, false);
            self.local.setup = self.local.made_with.clone();
            self.save();
        }
        Ok(())
    }

    fn begin_setup(&mut self) -> bool {
        if self.setup.is_some() {
            return true;
        }
        let Some(setup) = self.local.setup.clone() else {
            return false;
        };
        self.record(EventKind::TurnStarted);
        if let Some(script) = &setup.script {
            self.record(setup_step(script, StepStatus::Running, None));
        }
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        let (thread, port) = (self.thread, self.local.port);
        self.setup = Some(Box::pin(async move {
            let (folder, files) = (tree.path.clone(), setup.copy);
            meh_telemetry::blocking(move || worktree::copy(&repo, &tree, &files))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("couldn't copy the project's files: {e}"))?;
            match setup.script {
                Some(script) => run_script(&script, &folder, thread, port, SETUP_LIMIT).await,
                None => Ok(()),
            }
        }));
        true
    }

    fn set_up(&mut self, result: std::result::Result<(), String>) {
        self.setup = None;
        self.local.made_with = self.local.setup.take();
        let made_with = self.local.made_with.as_ref();
        let script = made_with.and_then(|setup| setup.script.clone());
        let status = if result.is_ok() {
            StepStatus::Done
        } else {
            StepStatus::Failed
        };
        let error = result.err();
        if let Some(script) = script {
            self.record(setup_step(&script, status, error.clone()));
        }
        if let Some(error) = error {
            self.local
                .notes
                .push(format!("The project's setup script failed:\n{error}"));
        }
        self.save();
    }

    fn save(&mut self) {
        let (thread, local) = (self.thread, self.local.clone());
        let saved = self.at_all_costs(|store| store.set_local(thread, &local));
        self.is_unsaved = saved.as_ref().is_err_and(StoreError::may_pass);
        if let Err(error) = saved {
            tracing::error!("exception.message" = %error, "gen_ai.conversation.id" = %self.thread, "couldn't save a thread");
        }
    }

    async fn deliver(&mut self) {
        self.hand_over(false).await;
    }

    async fn hand_over(&mut self, between: bool) {
        let working = self.summary.running && self.agent.is_some();
        let is_held = self.summary.paused_until_ms.is_some() || self.summary.sign_in.is_some();
        let at_once = |(agent, _): &Running| agent.capabilities().steers_at_once;
        let between = between || self.agent.as_ref().is_some_and(at_once);
        let has_no_room = self.out_of_room || !self.unwritten.is_empty();
        if is_held || has_no_room || (working && !between) {
            return;
        }
        let queued = match self.queued() {
            Ok(None) if self.local.nudge.is_none() => return,
            Ok(queued) => queued,
            Err(error) => return self.fail(error.to_string()),
        };
        let is_new = |queued: &Queued| queued.last > self.local.held_at;
        if self.local.nudge.is_none() && !queued.as_ref().is_some_and(is_new) {
            return;
        }
        let from_a_person = queued.as_ref().is_some_and(|queued| queued.from_a_person);
        let nobody_asked = !from_a_person && !self.local.next_turn_is_free;
        if nobody_asked && !working && self.local.wakes >= MOST_WAKES {
            return self.set_aside(queued.as_ref());
        }
        let is_first_turn = queued.is_some() && self.local.session.is_none();
        if !self.summary.running && !self.has_slot() {
            return;
        }
        if let Err(error) = self.unpack().await {
            self.hold(queued.as_ref());
            return self.fail(error.to_string());
        }
        if self.begin_setup() {
            return;
        }
        if working && let Some((agent, _)) = &self.agent {
            let mut content = queued
                .as_ref()
                .map_or_else(Vec::new, |queued| queued.content.clone());
            content.extend(self.local.nudge.as_deref().map(note));
            if agent.capabilities().steer && agent.steer(&content).await.is_ok() {
                self.local.nudge = None;
                self.local.next_turn_is_free = false;
                self.save();
                self.handed(queued.as_ref());
            }
            return;
        }
        self.local.wakes += u32::from(nobody_asked && !is_first_turn);
        self.local.next_turn_is_free = false;
        let nudge = self.local.nudge.take();
        let content = match (&queued, nudge) {
            (None, nudge) => nudge
                .map(|news| Block::text(self.with_a_quiet_end(news)))
                .into_iter()
                .collect(),
            (Some(queued), nudge) => {
                self.local.notes.extend(nudge);
                queued.content.clone()
            }
        };
        self.save();
        self.start_turn(&content, queued).await;
    }

    fn has_slot(&mut self) -> bool {
        if self.slot.is_some() {
            return true;
        }
        if self.waiting.is_some() {
            return false;
        }
        let slots = self.shared.slots.clone();
        if let Ok(slot) = slots.clone().try_acquire_owned() {
            self.slot = Some(slot);
            return true;
        }
        let place = InLine::new(&self.shared.line);
        let ahead = place.ahead;
        self.waiting = Some(Box::pin(async move {
            let slot = slots.acquire_owned().await.ok();
            drop(place);
            slot
        }));
        let (name, most) = (self.shared.name.lock().unwrap().clone(), self.shared.most);
        let ahead = match ahead {
            0 => String::new(),
            ahead => format!(", {ahead} ahead"),
        };
        let text = format!("Waiting for {name}{ahead}. It runs {most} at once.");
        self.record(EventKind::Note { text });
        false
    }

    fn queued(&self) -> Result<Option<Queued>> {
        self.shared.store.with(|store| self.queued_in(store))
    }

    fn queued_in(&self, store: &Store) -> Result<Option<Queued>> {
        let mut messages = vec![];
        let mut last = 0;
        let mut people = BTreeSet::new();
        let mut after = self.local.delivered;
        loop {
            let page = store.after(self.thread, after, 500)?;
            let Some(end) = page.last() else { break };
            after = end.seq;
            for event in page {
                match event.kind {
                    EventKind::UserMessage {
                        id,
                        content,
                        queued,
                        device,
                    } => {
                        if device.is_some() {
                            people.insert(id);
                        }
                        messages.push((id, content, queued));
                        last = event.seq;
                    }
                    EventKind::MessageEdited { id, content } => {
                        let edited = messages.iter_mut().find(|(its, ..)| *its == id);
                        if let Some((_, old, _)) = edited {
                            *old = content;
                        }
                    }
                    EventKind::MessageRemoved { id } => messages.retain(|(its, ..)| *its != id),
                    _ => {}
                }
            }
        }
        if messages.is_empty() {
            return Ok(None);
        }
        let from_a_person = messages.iter().any(|(id, ..)| people.contains(id));
        let shown = messages.iter().filter(|(.., queued)| *queued);
        let waiting = shown.map(|(id, ..)| *id).collect();
        let mut content: Vec<_> = messages.into_iter().flat_map(|(_, c, _)| c).collect();
        store.whole(self.thread, &mut content)?;
        Ok(Some(Queued {
            content,
            waiting,
            last,
            from_a_person,
        }))
    }

    fn still_queued(&self, message: MessageId) -> Result<()> {
        let queued = self.queued()?;
        let found = queued.is_some_and(|queued| queued.waiting.contains(&message));
        found.then_some(()).ok_or(WorkerError::Taken)
    }

    fn begin_trace(&mut self, content: &[Block]) {
        let harness = self.shared.launcher.harness(self.summary.profile);
        let choice = &self.summary.choice;
        self.traced.begin(self.thread, harness, choice, content);
        self.shared.trace(self.thread, self.traced.here());
    }

    async fn start_turn(&mut self, content: &[Block], queued: Option<Queued>) {
        self.begin_trace(content);
        let span = self.traced.span();
        self.launch_and_send(content, queued).instrument(span).await;
    }

    async fn launch_and_send(&mut self, content: &[Block], queued: Option<Queued>) {
        let model = &self.summary.choice.model;
        self.agent.take_if(|(agent, _)| !agent.can_run(model));
        if self.agent.is_none() {
            let launch = Launch {
                thread: self.thread,
                profile: self.summary.profile,
                folder: self.local.worktree.path.clone(),
                resume: self.local.session.clone(),
                choice: self.summary.choice.clone(),
                port: self.local.port,
            };
            match self.shared.launcher.launch(launch).await {
                Ok((agent, _)) if !agent.is_signed_in() => {
                    return self.start_unheard(content, queued.as_ref());
                }
                Ok(running) => {
                    self.local.session = Some(running.0.session());
                    self.agent = Some(running);
                    let launcher = &self.shared.launcher;
                    let remark = launcher.remark(self.summary.profile, &self.summary.choice);
                    if let Some(text) = remark {
                        self.record(EventKind::Note { text });
                    }
                }
                Err(error) => {
                    tracing::error!(
                        "exception.message" = error,
                        "gen_ai.conversation.id" = %self.thread,
                        "couldn't start an agent"
                    );
                    if queued.is_none() {
                        self.local.notes.extend(texts(content));
                    }
                    self.hold(queued.as_ref());
                    return self.fail(error);
                }
            }
        }
        self.handed(queued.as_ref());
        let choice = self.summary.choice.clone();
        let content = self.with_notes(content, queued.is_none());
        let Some((agent, _)) = &mut self.agent else {
            return;
        };
        if let Err(error) = agent.send(&content, &choice).await {
            self.fail(error);
        }
    }

    fn start_unheard(&mut self, content: &[Block], queued: Option<&Queued>) {
        self.tries_again = false;
        if queued.is_none() {
            self.local.notes.extend(texts(content));
            self.save();
        }
        self.record(EventKind::TurnStarted);
        self.signed_out();
        self.record(EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            usage: Usage::default(),
        });
    }

    fn with_notes(&mut self, content: &[Block], first: bool) -> Vec<Block> {
        let mut content = content.to_vec();
        let mut notes = std::mem::take(&mut self.local.notes);
        notes.extend(std::mem::take(&mut self.local.contexts).into_values());
        if !notes.is_empty() {
            let notes = notes.join("\n\n");
            content.insert(if first { 0 } else { content.len() }, note(&notes));
            self.save();
        }
        content
    }

    fn hold(&mut self, queued: Option<&Queued>) {
        self.local.notes.extend(self.local.nudge.take());
        if let Some(queued) = queued {
            self.local.held_at = queued.last;
        }
        self.save();
    }

    fn handed(&mut self, queued: Option<&Queued>) {
        let Some(queued) = queued else { return };
        self.local.delivered = queued.last;
        self.save();
        if !queued.waiting.is_empty() {
            self.record(EventKind::Delivered {
                messages: queued.waiting.clone(),
            });
        }
    }

    fn wake(&mut self, why: String, note: &str) {
        if self.summary.archived.is_some() {
            self.local.notes.push(why);
        } else if self.summary.running || self.local.wakes < MOST_WAKES {
            self.nudge(why);
        } else {
            self.local.notes.push(why);
            self.wait_for_you(format!("{note} {}", waits_for_you()));
        }
        self.save();
    }

    fn set_aside(&mut self, queued: Option<&Queued>) {
        let said = queued.into_iter().flat_map(|queued| texts(&queued.content));
        self.local.notes.extend(said);
        self.local.notes.extend(self.local.nudge.take());
        self.handed(queued);
        self.save();
        self.wait_for_you(waits_for_you());
    }

    fn wait_for_you(&mut self, text: String) {
        self.record(EventKind::Note { text: text.clone() });
        let thread = self.thread;
        let _ = self
            .shared
            .updates
            .send(Update::WaitsForYou { thread, text });
    }

    fn fail(&mut self, error: String) {
        let end = TurnEnd::Failed {
            error: sentence(&error),
        };
        self.record(EventKind::TurnFinished {
            end,
            usage: Usage::default(),
        });
    }

    fn forget_background(&mut self) {
        if !self.summary.background.is_empty() {
            self.record(EventKind::Background { tasks: vec![] });
        }
    }

    fn cut_off_background(&mut self, why: &str) {
        let tasks = self.summary.background.iter();
        let what: Vec<_> = tasks.map(|task| task.subject.clone()).collect();
        self.forget_background();
        if !what.is_empty() {
            let text = format!("{why}: {}.", words::all(&what));
            self.record(EventKind::Note { text });
        }
    }

    fn record(&mut self, kind: EventKind) {
        let (thread, at_ms) = (self.thread, now_ms());
        let written = self
            .write_rest()
            .and_then(|()| self.at_all_costs(|store| store.append(thread, at_ms, kind.clone())));
        match written {
            Ok(written) => drop(self.logged(written)),
            Err(error) => {
                self.couldnt_log(&error);
                if error.may_pass() {
                    self.out_of_room |= matches!(error, StoreError::Full);
                    self.unwritten.push_back((at_ms, kind));
                }
            }
        }
    }

    fn couldnt_log(&self, error: &StoreError) {
        tracing::error!("exception.message" = %error, "gen_ai.conversation.id" = %self.thread, "couldn't log an event");
    }

    async fn catch_up(&mut self) {
        while let Some(output) = self
            .agent
            .as_mut()
            .and_then(|(_, outputs)| outputs.try_recv().ok())
        {
            self.output(Some(output)).await;
        }
    }

    async fn output(&mut self, output: Option<Output>) {
        match output {
            Some(Output::Event(kind)) => {
                let ended = matches!(kind, EventKind::TurnFinished { .. });
                let went_well = matches!(
                    &kind,
                    EventKind::TurnFinished {
                        end: TurnEnd::Finished,
                        ..
                    }
                );
                let done = matches!(&kind, EventKind::Step(step)
                    if step.status != StepStatus::Running && step.helper.is_none());
                if let EventKind::Asked { id, .. } = &kind {
                    self.native = Some(*id);
                }
                self.record(kind);
                if done {
                    self.hand_over(true).await;
                }
                if ended {
                    self.native = None;
                    self.outlived = self.summary.question.is_some();
                    if std::mem::take(&mut self.tries_again) && went_well {
                        self.sign_in_works(true);
                    }
                    if self.summary.sign_in.is_some() {
                        self.agent = None;
                        self.forget_background();
                    }
                    self.deliver().await;
                }
            }
            Some(Output::Live(live)) => {
                let _ = self.shared.updates.send(Update::Live {
                    thread: self.thread,
                    live,
                });
            }
            Some(Output::Quota(readings)) => {
                let profile = self.summary.profile;
                let _ = self
                    .shared
                    .updates
                    .send(Update::Quota { profile, readings });
            }
            Some(Output::SignedOut) => self.signed_out(),
            None => {
                self.agent = None;
                self.native = None;
                self.cut_off_background("The agent stopped while this ran in the background");
                if self.summary.running {
                    self.traced.span().in_scope(|| {
                        tracing::error!(
                            "gen_ai.conversation.id" = %self.thread,
                            "an agent stopped unexpectedly"
                        );
                    });
                    self.fail("the agent stopped unexpectedly".to_owned());
                }
            }
        }
    }

    fn resume_in(&self) -> Option<Duration> {
        let until = self
            .summary
            .paused_until_ms
            .filter(|_| self.summary.auto_resume)?;
        Some(Duration::from_millis(until.saturating_sub(now_ms())))
    }

    fn why_now(&self) -> &'static str {
        if self.summary.tries_again {
            return "Your usage limit may have reset.";
        }
        "Your usage limit has reset."
    }

    fn signed_out(&mut self) {
        let profile = self.summary.profile;
        let name = self.shared.name.lock().unwrap().clone();
        let text = self.shared.launcher.sign_in_words(profile, &name);
        let told = !self.shared.signed_out.lock().unwrap().insert(profile);
        self.record(EventKind::SignInNeeded { text, told });
        self.sign_in_works(false);
    }

    fn sign_in_works(&self, works: bool) {
        let profile = self.summary.profile;
        let update = Update::SignIn { profile, works };
        let _ = self.shared.updates.send(update);
    }

    async fn resume(&mut self, why: &str) {
        self.record(EventKind::Resumed);
        self.local.next_turn_is_free = true;
        if self.local.nudge.is_none() && matches!(self.queued(), Ok(None)) {
            self.nudge(format!("{why} Carry on where you left off."));
        }
        self.save();
        self.deliver().await;
    }

    fn with_a_quiet_end(&self, news: String) -> String {
        if self.local.wakes == 0 || self.summary.parent.is_some() {
            return news;
        }
        format!("{news}\n\n{NOBODY_ASKED}")
    }

    fn nudge(&mut self, text: String) {
        let before = self.local.nudge.take();
        let all: Vec<_> = before.into_iter().chain([text]).collect();
        self.local.nudge = Some(all.join("\n\n"));
    }
}

fn nothing_lost(unsaved: &Unsaved, merged: bool) -> bool {
    !unsaved.uncommitted && (unsaved.unpushed == 0 || merged)
}

fn waits_for_you() -> String {
    format!("This thread has carried on {MOST_WAKES} times without you, so now it waits for you.")
}

fn note(text: &str) -> Block {
    Block::text(format!("<meh-note>\n{text}\n</meh-note>"))
}

struct InLine {
    line: Arc<AtomicU32>,
    ahead: u32,
}

impl InLine {
    fn new(line: &Arc<AtomicU32>) -> Self {
        let ahead = line.fetch_add(1, Ordering::Relaxed);
        let line = line.clone();
        Self { line, ahead }
    }
}

impl Drop for InLine {
    fn drop(&mut self) {
        self.line.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn next_output(
    agent: &mut Option<(Box<dyn Agent>, mpsc::UnboundedReceiver<Output>)>,
) -> Option<Output> {
    match agent {
        Some((_, outputs)) => outputs.recv().await,
        None => std::future::pending().await,
    }
}

async fn finished(script: Option<&mut SettingUp>) -> std::result::Result<(), String> {
    match script {
        Some(script) => script.await,
        None => std::future::pending().await,
    }
}

async fn turn_came(waiting: &mut Option<WaitingForSlot>) -> Option<OwnedSemaphorePermit> {
    match waiting {
        Some(waiting) => waiting.await,
        None => std::future::pending().await,
    }
}

fn setup_step(script: &str, status: StepStatus, error: Option<String>) -> EventKind {
    EventKind::Step(Step {
        id: "setup".to_owned(),
        kind: StepKind::Run,
        subject: script.to_owned(),
        status,
        files: vec![],
        result: error.map(Block::text).into_iter().collect(),
        helper: None,
        tool: Some("setup".to_owned()),
    })
}

async fn run_script(
    script: &str,
    folder: &Path,
    thread: ThreadId,
    port: Option<u16>,
    limit: Duration,
) -> std::result::Result<(), String> {
    let mut command = tokio::process::Command::new("sh");
    command
        .args(["-c", &format!("exec 2>&1\n{script}")])
        .current_dir(folder)
        .envs(processes::environment(thread, port))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut running = command.spawn().map_err(|e| e.to_string())?;
    let said = Arc::<Mutex<Vec<u8>>>::default();
    let listening = running
        .stdout
        .take()
        .map(|output| tokio::spawn(listen(output, said.clone())));
    let ended = tokio::time::timeout(limit, running.wait()).await;
    let (why, was_stopped) = match ended {
        Ok(Ok(status)) if status.success() => return Ok(()),
        Ok(Ok(status)) => {
            if let Some(listening) = listening {
                let _ = tokio::time::timeout(LAST_WORDS, listening).await;
            }
            (status.to_string(), false)
        }
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => {
            processes::stop_soon(thread).await;
            let minutes = limit.as_secs() / 60;
            let why = format!("It wasn't done after {minutes} minutes, so meh stopped it.");
            (why, true)
        }
    };
    let said = said.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&said);
    let lines = text.lines().collect::<Vec<_>>();
    let end = lines[lines.len().saturating_sub(40)..].join("\n");
    Err(if end.trim().is_empty() {
        why
    } else if was_stopped {
        format!("{why} The end of what it said:\n{end}")
    } else {
        end
    })
}

async fn listen(mut output: impl AsyncRead + Unpin, said: Arc<Mutex<Vec<u8>>>) {
    let mut heard = [0; 8 * 1024];
    while let Ok(read @ 1..) = output.read(&mut heard).await {
        let mut said = said.lock().unwrap();
        said.extend_from_slice(&heard[..read]);
        let extra = said.len().saturating_sub(MOST_SAID);
        said.drain(..extra);
    }
}

fn free_port() -> Option<u16> {
    (0..50)
        .map(|_| rand::random_range(20_000..30_000))
        .find(|port| std::net::TcpListener::bind(("127.0.0.1", *port)).is_ok())
}

async fn sleep(duration: Option<Duration>) {
    tokio::time::sleep(duration.unwrap_or_default()).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{Capabilities, Inspected, NotSignedIn, Reply, SignIn};
    use crate::aside::tests::goes_on_while_locked;
    use crate::spare::Spare;
    use meh_proto::{content::Data, event::BackgroundTask, profile::Harness, thread::Mark};
    use std::process::Command as Process;

    #[derive(Default)]
    struct Script {
        heard: Vec<String>,
        launches: Vec<Option<String>>,
        say: Option<mpsc::UnboundedSender<Output>>,
        steerable: bool,
        steers_at_once: bool,
        signed_out: bool,
        broken: bool,
        too_old_for: Option<String>,
        panics: usize,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Script>>);

    impl Fake {
        fn say(&self, kind: EventKind) {
            self.0
                .lock()
                .unwrap()
                .say
                .as_ref()
                .unwrap()
                .send(Output::Event(kind))
                .unwrap();
        }

        fn heard(&self) -> Vec<String> {
            self.0.lock().unwrap().heard.clone()
        }

        fn hear(&self, verb: &str, content: &[Block]) {
            let text = content.iter().map(|b| match b {
                Block::Text { text } => text.as_str(),
                Block::Image {
                    data: Data::Blob { .. },
                    ..
                } => "missing",
                _ => "?",
            });
            let text = format!("{verb} {}", text.collect::<Vec<_>>().join("+"));
            self.0.lock().unwrap().heard.push(text);
        }

        fn panic_if_told_to(&self) {
            let mut script = self.0.lock().unwrap();
            let left = script.panics.checked_sub(1);
            script.panics = left.unwrap_or_default();
            drop(script);
            assert!(left.is_none(), "on purpose");
        }
    }

    impl Agent for Fake {
        fn session(&self) -> String {
            "session-1".into()
        }
        fn capabilities(&self) -> Capabilities {
            let script = self.0.lock().unwrap();
            Capabilities {
                steer: script.steerable,
                steers_at_once: script.steers_at_once,
                ..crate::adapter::codex::CAPABILITIES
            }
        }
        fn send<'a>(&'a mut self, content: &'a [Block], _: &'a ModelChoice) -> Reply<'a, ()> {
            self.hear("send", content);
            self.panic_if_told_to();
            self.say(EventKind::TurnStarted);
            Box::pin(async { Ok(()) })
        }
        fn steer<'a>(&'a self, content: &'a [Block]) -> Reply<'a, ()> {
            self.hear("steer", content);
            Box::pin(async { Ok(()) })
        }
        fn interrupt(&self) -> Reply<'_, ()> {
            self.panic_if_told_to();
            self.say(finished(TurnEnd::Interrupted));
            Box::pin(async { Ok(()) })
        }
        fn close(&self) -> Reply<'_, ()> {
            self.hear("close", &[]);
            Box::pin(async { Ok(()) })
        }
        fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
            self.hear("stop_task", &[Block::text(task)]);
            Box::pin(async { Ok(()) })
        }
        fn answer(&self, _: QuestionId, answer: &str) -> std::result::Result<(), String> {
            self.hear("answer", &[Block::text(answer)]);
            Ok(())
        }
        fn can_run(&self, model: &str) -> bool {
            self.0.lock().unwrap().too_old_for.as_deref() != Some(model)
        }
    }

    impl Launcher for Fake {
        fn launch(&self, launch: Launch) -> Reply<'_, Running> {
            let mut script = self.0.lock().unwrap();
            script.launches.push(launch.resume);
            if script.broken {
                return Box::pin(async { Err("Codex isn't signed in here".to_owned()) });
            }
            if script.signed_out {
                return Box::pin(async { Ok(NotSignedIn::running()) });
            }
            let (say, outputs) = mpsc::unbounded_channel();
            script.say = Some(say);
            let agent: Box<dyn Agent> = Box::new(self.clone());
            Box::pin(async { Ok((agent, outputs)) })
        }
        fn remark(&self, _: ProfileId, choice: &ModelChoice) -> Option<String> {
            let script = self.0.lock().unwrap();
            let is_old = script.too_old_for.as_ref() == Some(&choice.model);
            is_old.then(|| "Yours is too old.".to_owned())
        }
        fn set_profile(&self, _: ProfileId, _: Harness, _: SignIn) {}
        fn inspect<'a>(&'a self, _: Harness, _: &'a SignIn) -> Reply<'a, Inspected> {
            Box::pin(async { Ok((None, vec![])) })
        }
        fn sign_in(
            &self,
            _: Harness,
            _: Option<&Path>,
        ) -> std::result::Result<crate::adapter::Command, String> {
            Err("nothing to sign in to".into())
        }
    }

    fn finished(end: TurnEnd) -> EventKind {
        EventKind::TurnFinished {
            end,
            usage: Usage::default(),
        }
    }

    struct Bench {
        dir: PathBuf,
        fake: Fake,
        worker: Worker,
        updates: broadcast::Receiver<Update>,
        setup: Setup,
        profile: ProfileId,
    }

    impl Bench {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("meh-worker-{}", ThreadId::made_at(1)));
            std::fs::create_dir_all(dir.join("repo")).unwrap();
            std::fs::create_dir_all(dir.join("trees")).unwrap();
            let git = "git init -q -b main && git -c user.name=T -c user.email=t@example.com \
                       -c commit.gpgsign=false commit -q --allow-empty -m first";
            let status = Process::new("sh")
                .args(["-c", git])
                .current_dir(dir.join("repo"))
                .status();
            assert!(status.unwrap().success());
            let fake = Fake::default();
            let store = Store::open(&dir.join("threads.db")).unwrap();
            let worker = Worker::start(store, Arc::new(fake.clone())).unwrap();
            let updates = worker.updates();
            Self {
                dir,
                fake,
                worker,
                updates,
                setup: Setup::default(),
                profile: ProfileId::made_at(1),
            }
        }

        fn restart(&mut self) {
            let store = Store::open(&self.dir.join("threads.db")).unwrap();
            self.worker = Worker::start(store, Arc::new(self.fake.clone())).unwrap();
            self.updates = self.worker.updates();
        }

        async fn thread(&self, text: &str) -> ThreadId {
            let new = NewThread {
                id: ThreadId::made_at(now_ms()),
                title: None,
                setup: self.setup.clone(),
                project: ProjectId::made_at(1),
                profile: self.profile,
                choice: ModelChoice {
                    model: "m".into(),
                    effort: None,
                },
                repo: self.dir.join("repo"),
                root: self.dir.join("trees"),
                from: "main".into(),
                parent: None,
                content: vec![Block::text(text)],
                device: None,
            };
            self.worker.create(new).await.unwrap()
        }

        async fn tell(&self, thread: ThreadId, text: &str) {
            self.worker
                .send(thread, vec![Block::text(text)], None)
                .await
                .unwrap();
        }

        async fn say_as_a_person(&self, thread: ThreadId, text: &str) {
            let person = Some(DeviceId::made_at(1));
            let content = vec![Block::text(text)];
            self.worker.send(thread, content, person).await.unwrap();
        }

        async fn finish(&mut self) -> Summary {
            self.fake.say(finished(TurnEnd::Finished));
            self.until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
                .await
        }

        async fn use_up_turns_without_a_person(&mut self, thread: ThreadId) {
            for n in 1..=MOST_WAKES {
                self.finish().await;
                self.tell(thread, &format!("from a thread {n}")).await;
                self.started().await;
            }
        }

        async fn until(&mut self, mut wanted: impl FnMut(&EventKind) -> bool) -> Summary {
            loop {
                let wait = tokio::time::timeout(Duration::from_secs(5), self.updates.recv());
                if let Update::Event { event, summary, .. } =
                    wait.await.expect("timed out").unwrap()
                    && wanted(&event.kind)
                {
                    return *summary;
                }
            }
        }

        async fn started(&mut self) {
            self.until(|kind| *kind == EventKind::TurnStarted).await;
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn background_work_outlives_the_turn_but_not_the_agent() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let tests = BackgroundTask {
            id: "b1".into(),
            subject: "Run the tests".into(),
            since_ms: None,
        };
        bench.fake.say(EventKind::Background {
            tasks: vec![tests.clone()],
        });
        bench.fake.say(finished(TurnEnd::Finished));
        let summary = bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        assert_eq!(summary.mark(), Mark::Running);
        assert_eq!(summary.background[0].subject, "Run the tests");
        assert!(summary.background[0].since_ms.is_some());
        bench.fake.0.lock().unwrap().say = None;
        let summary = bench
            .until(|kind| *kind == EventKind::Background { tasks: vec![] })
            .await;
        assert_eq!(summary.mark(), Mark::Idle);
        bench
            .until(|kind| {
                says(
                    kind,
                    "The agent stopped while this ran in the background: Run",
                )
            })
            .await;

        bench.tell(thread, "two").await;
        bench.started().await;
        bench.fake.say(EventKind::Background { tasks: vec![tests] });
        bench
            .until(|kind| matches!(kind, EventKind::Background { .. }))
            .await;
        bench.restart();
        assert!(bench.worker.summary(thread).unwrap().background.is_empty());
        let log = bench.worker.after(thread, 0, 100).unwrap();
        let told = |event: &Event| says(&event.kind, "mehd restarted while this ran");
        assert!(log.iter().any(told), "{log:?}");
    }

    async fn leaves_tests_running(bench: &mut Bench) -> ThreadId {
        let thread = bench.thread("one").await;
        bench.started().await;
        let tests = BackgroundTask {
            id: "b1".into(),
            subject: "Run the tests".into(),
            since_ms: None,
        };
        bench.fake.say(EventKind::Background { tasks: vec![tests] });
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        thread
    }

    #[tokio::test]
    async fn stopping_a_thread_also_stops_what_it_left_in_the_background() {
        let mut bench = Bench::new();
        let thread = leaves_tests_running(&mut bench).await;
        bench.worker.interrupt(thread).await.unwrap();
        bench
            .until(|kind| says(kind, "Stopped this in the background: Run the tests."))
            .await;
        assert_eq!(bench.fake.heard(), ["send one", "close "]);
        assert_eq!(
            bench.worker.summary(thread).unwrap().mark(),
            Mark::Idle,
            "and it didn't fail"
        );
        assert!(bench.worker.interrupt(thread).await.is_err());

        bench.tell(thread, "two").await;
        bench.started().await;
        let launches = bench.fake.0.lock().unwrap().launches.clone();
        assert_eq!(launches, [None, Some("session-1".to_owned())]);
    }

    #[tokio::test]
    async fn one_thing_in_the_background_can_be_stopped_by_itself() {
        let mut bench = Bench::new();
        let thread = leaves_tests_running(&mut bench).await;
        let gone = bench.worker.stop_task(thread, "b0".into()).await;
        assert!(gone.is_err(), "that one isn't running");
        bench.worker.stop_task(thread, "b1".into()).await.unwrap();
        bench
            .until(|kind| says(kind, "Stopped this in the background: Run the tests."))
            .await;
        let launches = bench.fake.0.lock().unwrap().launches.len();
        assert_eq!(launches, 1, "the agent goes on");
    }

    #[tokio::test]
    async fn an_update_waits_for_what_runs_in_the_background() {
        let mut bench = Bench::new();
        leaves_tests_running(&mut bench).await;
        assert!(!bench.worker.hold_turns());
        bench.fake.say(EventKind::Background { tasks: vec![] });
        bench
            .until(|kind| *kind == EventKind::Background { tasks: vec![] })
            .await;
        assert!(bench.worker.hold_turns(), "it gave its places back");
    }

    #[tokio::test]
    async fn a_big_picture_reaches_the_agent() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.fake.say(EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default(),
        });
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("AAAA".repeat(20_000)),
            name: None,
            size: None,
        };
        let sent = bench.worker.send(thread, vec![picture], None).await;
        sent.unwrap();
        bench.started().await;
        assert_eq!(bench.fake.heard().last().unwrap(), "send ?");
        let log = bench.worker.after(thread, 0, 100).unwrap();
        assert!(serde_json::to_string(&log).unwrap().len() < 5000);
    }

    #[tokio::test]
    async fn messages_sent_during_a_turn_wait_and_go_together() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.tell(thread, "two").await;
        bench.tell(thread, "three").await;
        assert_eq!(bench.fake.heard(), ["send one"]);
        bench.fake.say(finished(TurnEnd::Finished));
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one", "send two+three"]);
        assert_eq!(
            bench.fake.0.lock().unwrap().launches.len(),
            1,
            "one agent throughout"
        );
    }

    #[tokio::test]
    async fn a_thread_goes_on_after_a_panic() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.fake.0.lock().unwrap().panics = 1;
        let interrupted = bench.worker.interrupt(thread).await;
        assert!(matches!(interrupted, Err(WorkerError::Gone)));
        bench.tell(thread, "two").await;
        let summary = bench.until(|kind| *kind == finished(crashed())).await;
        assert!(!summary.running);
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one", "send two"]);
        let launches = bench.fake.0.lock().unwrap().launches.clone();
        assert_eq!(launches, [None, Some("session-1".to_owned())]);
    }

    #[tokio::test]
    async fn a_thread_that_keeps_panicking_stops_alone() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.finish().await;
        bench.fake.0.lock().unwrap().panics = usize::MAX;
        let mut sent = 0;
        let person = Some(DeviceId::made_at(1));
        let again = || vec![Block::text("again")];
        while bench.worker.send(thread, again(), person).await.is_ok() {
            sent += 1;
            assert!(sent < 20);
        }
        bench
            .until(|kind| matches!(kind, EventKind::Note { text } if text.contains("keeps going wrong")))
            .await;
        assert!(!bench.worker.is_broken());

        bench.fake.0.lock().unwrap().panics = 0;
        bench.thread("another").await;
        bench.started().await;
        assert_eq!(bench.fake.heard().last().unwrap(), "send another");
    }

    #[tokio::test]
    async fn a_panic_while_using_the_database_breaks_the_worker_but_it_can_stop() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        assert!(!bench.worker.is_broken());
        let shared = bench.worker.shared.clone();
        let panicked = std::thread::spawn(move || {
            shared.store.with(|_| panic!("on purpose"));
        });
        assert!(panicked.join().is_err());
        assert!(bench.worker.is_broken());
        assert_eq!(bench.worker.threads(), [thread]);
        let stopping = bench.worker.stop();
        tokio::time::timeout(Duration::from_secs(10), stopping)
            .await
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_slow_database_holds_up_nothing_else() {
        let bench = Bench::new();
        let writes = |key: &'static str| {
            let worker = bench.worker.clone();
            async move { worker.set_setting(key, &1).unwrap() }
        };
        let database = bench.dir.join("threads.db");
        goes_on_while_locked(&database, vec![writes("one"), writes("two")]).await;
        assert_eq!(bench.worker.setting::<u32>("two").unwrap(), 1);
    }

    #[tokio::test]
    async fn a_busy_computer_runs_threads_in_turn() {
        let mut bench = Bench::new();
        let store = Store::open(&bench.dir.join("threads.db")).unwrap();
        bench.worker = Worker::start_with(store, Arc::new(bench.fake.clone()), 1).unwrap();
        bench.worker.set_name("linux-02".into());
        bench.updates = bench.worker.updates();
        bench.thread("one").await;
        bench.started().await;
        let mut waiting = vec![];
        for text in ["two", "three"] {
            bench.thread(text).await;
            bench
                .until(|kind| {
                    if let EventKind::Note { text } = kind {
                        waiting.push(text.clone());
                    }
                    matches!(kind, EventKind::Note { .. })
                })
                .await;
        }
        assert_eq!(
            waiting,
            [
                "Waiting for linux-02. It runs 1 at once.",
                "Waiting for linux-02, 1 ahead. It runs 1 at once."
            ]
        );
        assert_eq!(bench.fake.heard(), ["send one"]);
        for next in ["send two", "send three"] {
            bench.fake.say(finished(TurnEnd::Finished));
            bench.started().await;
            assert_eq!(bench.fake.heard().last().unwrap(), next);
        }
    }

    #[tokio::test]
    async fn a_pull_request_wakes_a_thread_a_few_times_at_most() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        for n in 1..=3 {
            bench.fake.say(finished(TurnEnd::Finished));
            bench
                .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
                .await;
            bench.worker.wake(thread, format!("fix {n}")).await.unwrap();
            bench.started().await;
        }
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        bench.worker.wake(thread, "fix 4".into()).await.unwrap();
        let log = bench.worker.after(thread, 0, 100).unwrap();
        let note = log.iter().rev().find_map(|event| match &event.kind {
            EventKind::Note { text } => Some(text.as_str()),
            _ => None,
        });
        let note = note.unwrap();
        assert!(
            note.starts_with("fix 4 This thread has carried on 3 times"),
            "{note}"
        );
        bench.say_as_a_person(thread, "two").await;
        bench.started().await;
        let heard = bench.fake.heard();
        let fixes = [1, 2, 3].map(|n| format!("send fix {n}\n\n{NOBODY_ASKED}"));
        assert_eq!(heard[1..4], fixes);
        assert_eq!(heard[4], "send two+<meh-note>\nfix 4\n</meh-note>");
    }

    #[tokio::test]
    async fn threads_start_a_few_turns_in_a_row_at_most() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.use_up_turns_without_a_person(thread).await;
        bench.finish().await;
        bench.restart();
        bench.tell(thread, "one too many").await;
        let log = bench.worker.after(thread, 0, 100).unwrap();
        let note = format!("one too many {}", waits_for_you());
        assert_eq!(log.last().unwrap().kind, EventKind::Note { text: note });
        assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Idle);
        assert_eq!(bench.fake.heard().len(), 4);

        bench.say_as_a_person(thread, "go on").await;
        bench.started().await;
        let expected = "send go on+<meh-note>\none too many\n</meh-note>";
        assert_eq!(bench.fake.heard()[4], expected);
        bench.use_up_turns_without_a_person(thread).await;
        assert_eq!(bench.fake.heard().len(), 8, "it starts counting again");
    }

    #[tokio::test]
    async fn messages_between_busy_threads_count_too() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        for n in 1..=MOST_WAKES {
            bench.tell(thread, &format!("from a thread {n}")).await;
            bench.fake.say(finished(TurnEnd::Finished));
            bench.started().await;
        }
        bench.tell(thread, "one too many").await;
        bench.fake.say(finished(TurnEnd::Finished));
        let summary = bench
            .until(|kind| matches!(kind, EventKind::Note { .. }))
            .await;
        assert!(!summary.due && !summary.running);
        assert_eq!(bench.fake.heard().len(), 4);

        bench.say_as_a_person(thread, "go on").await;
        bench.started().await;
        let expected = "send go on+<meh-note>\none too many\n</meh-note>";
        assert_eq!(bench.fake.heard()[4], expected);
    }

    #[tokio::test]
    async fn a_persons_message_starts_a_turn_whatever_else_is_queued() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.use_up_turns_without_a_person(thread).await;
        bench.say_as_a_person(thread, "from you").await;
        bench.tell(thread, "from a thread").await;
        bench.fake.say(finished(TurnEnd::Finished));
        bench.started().await;
        assert_eq!(bench.fake.heard()[4], "send from you+from a thread");
        assert_eq!(bench.worker.local(thread).unwrap().wakes, 0);
    }

    #[tokio::test]
    async fn a_turn_cut_off_by_a_limit_resumes_whatever_came_since() {
        for from_a_thread in [true, false] {
            let mut bench = Bench::new();
            let thread = bench.thread("one").await;
            bench.started().await;
            bench.use_up_turns_without_a_person(thread).await;
            if from_a_thread {
                bench.tell(thread, "news").await;
            } else {
                bench.worker.wake(thread, "news".into()).await.unwrap();
            }
            bench.fake.say(EventKind::Paused {
                window: "5-hour".into(),
                until_ms: now_ms() + 100,
                auto_resume: true,
                tries_again: false,
            });
            bench.fake.say(finished(TurnEnd::Interrupted));
            bench.started().await;
            let heard = bench.fake.heard().pop().unwrap();
            assert!(heard.starts_with("send news"), "{heard}");
            let wakes = bench.worker.local(thread).unwrap().wakes;
            assert_eq!(wakes, MOST_WAKES, "resuming isn't counted");
        }
    }

    #[tokio::test]
    async fn news_that_comes_during_a_turn_counts_if_it_starts_another() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        for n in 1..=MOST_WAKES {
            for news in ["a", "b"] {
                let news = format!("{news}{n}");
                bench.worker.wake(thread, news).await.unwrap();
            }
            bench.fake.say(finished(TurnEnd::Finished));
            bench.started().await;
            let wakes = bench.worker.local(thread).unwrap().wakes;
            assert_eq!(wakes, n, "once a turn, however much news");
        }
        bench.worker.wake(thread, "too late".into()).await.unwrap();
        bench.fake.say(finished(TurnEnd::Finished));
        let is_note = |kind: &EventKind| matches!(kind, EventKind::Note { .. });
        assert!(!bench.until(is_note).await.running);
        assert_eq!(bench.fake.heard().len(), 4);

        bench.say_as_a_person(thread, "go on").await;
        bench.started().await;
        let expected = "send go on+<meh-note>\ntoo late\n</meh-note>";
        assert_eq!(bench.fake.heard()[4], expected);
    }

    #[tokio::test]
    async fn news_heard_during_a_turn_isnt_counted() {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().steerable = true;
        let thread = bench.thread("one").await;
        bench.started().await;
        for n in 0..=MOST_WAKES {
            bench.worker.wake(thread, n.to_string()).await.unwrap();
            bench.worker.tool_done(thread).await.unwrap();
        }
        assert_eq!(bench.fake.heard().len(), 5);
        assert_eq!(bench.worker.local(thread).unwrap().wakes, 0);
    }

    #[tokio::test]
    async fn your_answer_starts_a_turn_that_isnt_counted() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.use_up_turns_without_a_person(thread).await;
        let asked = bench.worker.ask_user(thread, "Which?".into(), vec![], None);
        asked.await.unwrap();
        let question = bench.finish().await.question.unwrap();
        let (answer, person) = ("This".to_owned(), DeviceId::made_at(1));
        let answered = bench.worker.answer(thread, question, answer, person);
        answered.await.unwrap();
        bench.started().await;
        assert!(bench.fake.heard()[4].contains("This"));
        assert_eq!(bench.worker.local(thread).unwrap().wakes, 0);
    }

    #[tokio::test]
    async fn a_name_from_a_person_beats_one_from_a_model() {
        let bench = Bench::new();
        let title = |thread| bench.worker.summary(thread).unwrap().title;
        let thread = bench.thread("one").await;
        bench
            .worker
            .suggest_title(thread, "Suggested".into())
            .await
            .unwrap();
        assert_eq!(title(thread), "Suggested");
        bench
            .worker
            .suggest_title(thread, "Again".into())
            .await
            .unwrap();
        assert_eq!(title(thread), "Suggested", "one is enough");
        let thread = bench.thread("two").await;
        bench.worker.rename(thread, "Mine".into()).await.unwrap();
        bench
            .worker
            .suggest_title(thread, "Suggested".into())
            .await
            .unwrap();
        assert_eq!(title(thread), "Mine");
    }

    fn step(id: &str, status: StepStatus) -> EventKind {
        EventKind::Step(Step {
            id: id.to_owned(),
            kind: StepKind::Run,
            subject: "ls".to_owned(),
            status,
            files: vec![],
            result: vec![],
            helper: None,
            tool: None,
        })
    }

    fn queued(log: &[Event]) -> Vec<MessageId> {
        let ids = log.iter().filter_map(|event| match &event.kind {
            EventKind::UserMessage {
                id, queued: true, ..
            } => Some(*id),
            _ => None,
        });
        ids.collect()
    }

    #[tokio::test]
    async fn a_working_agent_hears_between_two_tool_calls() {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().steerable = true;
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.fake.say(step("a", StepStatus::Running));
        bench.tell(thread, "two").await;
        bench.tell(thread, "three").await;
        assert_eq!(bench.fake.heard(), ["send one"], "it's in a tool call");
        let ids = queued(&bench.worker.after(thread, 0, 100).unwrap());
        assert_eq!(ids.len(), 2);
        bench.fake.say(step("a", StepStatus::Done));
        let messages = ids.clone();
        bench
            .until(|kind| {
                *kind
                    == EventKind::Delivered {
                        messages: messages.clone(),
                    }
            })
            .await;
        assert_eq!(bench.fake.heard(), ["send one", "steer two+three"]);
        let late = bench.worker.remove(thread, ids[0]).await;
        assert!(matches!(late, Err(WorkerError::Taken)));
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        bench.worker.rename(thread, "Again".into()).await.unwrap();
        assert_eq!(bench.fake.heard().len(), 2, "not sent a second time");
    }

    #[tokio::test]
    async fn a_queued_message_can_be_changed_or_taken_back() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        for text in ["two", "three", "four"] {
            bench.tell(thread, text).await;
        }
        let ids = queued(&bench.worker.after(thread, 0, 100).unwrap());
        let worker = &bench.worker;
        let better = vec![Block::text("two, but better")];
        worker.edit(thread, ids[0], better).await.unwrap();
        worker.remove(thread, ids[1]).await.unwrap();
        assert!(worker.remove(thread, ids[1]).await.is_err());
        bench.restart();
        bench.started().await;
        let heard = bench.fake.heard();
        assert_eq!(heard, ["send one", "send two, but better+four"]);
        let worker = &bench.worker;
        let all_gone = worker.edit(thread, ids[2], vec![Block::text("x")]).await;
        assert!(matches!(all_gone, Err(WorkerError::Taken)));
    }

    fn wait(text: &str) -> Wait {
        Wait {
            id: WaitId::made_at(now_ms()),
            what: meh_proto::event::Awaited::Checks,
            text: text.to_owned(),
            until_ms: now_ms() + 60_000,
        }
    }

    fn over(wait: &Wait) -> Over {
        Over {
            id: wait.id,
            end: WaitEnd::Happened,
            note: format!("{} is over.", wait.text),
            detail: format!("{} came", wait.text),
        }
    }

    #[tokio::test]
    async fn waits_that_end_together_start_one_turn() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let waits = ["a", "b", "c"].map(wait);
        for wait in &waits {
            bench.worker.wait(thread, wait.clone()).await.unwrap();
        }
        bench.fake.say(finished(TurnEnd::Finished));
        let idle = bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        assert_eq!(idle.mark(), Mark::Waiting);
        bench.restart();
        let waiting = bench.worker.summary(thread).unwrap().waits;
        assert_eq!(waiting, waits, "they outlast mehd");
        bench.worker.cancel_wait(thread, waits[2].id).await.unwrap();
        let ends = waits.iter().map(over).collect();
        bench.worker.waits_over(thread, ends).await.unwrap();
        bench.started().await;
        let heard = bench.fake.heard();
        assert_eq!(heard.len(), 2);
        assert!(heard[1].contains("+a came\n\nb came\n\n"), "{heard:?}");
        assert!(heard[1].contains("wait for c anymore"), "{heard:?}");
        assert_eq!(bench.worker.summary(thread).unwrap().waits, []);
    }

    #[tokio::test]
    async fn a_wait_that_ends_during_a_turn_is_heard_in_it() {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().steerable = true;
        let thread = bench.thread("one").await;
        bench.started().await;
        let wait = wait("a");
        bench.worker.wait(thread, wait.clone()).await.unwrap();
        bench
            .worker
            .waits_over(thread, vec![over(&wait)])
            .await
            .unwrap();
        assert_eq!(bench.fake.heard(), ["send one"]);
        bench.worker.tool_done(thread).await.unwrap();
        let expected = "steer <meh-note>\na came\n</meh-note>";
        assert_eq!(bench.fake.heard()[1..], [expected]);
        assert_eq!(bench.worker.local(thread).unwrap().nudge, None);
    }

    #[tokio::test]
    async fn an_update_waits_for_the_turn_and_starts_no_other() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        assert!(!bench.worker.hold_turns(), "a turn is running");
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        for _ in 0..100 {
            if bench.worker.hold_turns() {
                bench.tell(thread, "two").await;
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert_eq!(
                    bench.fake.heard(),
                    ["send one"],
                    "kept for after the update"
                );
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the turn is over, so the update can go ahead");
    }

    #[tokio::test]
    async fn a_limit_holds_messages_then_resumes_by_itself() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.tell(thread, "two").await;
        let until_ms = now_ms() + 300;
        let window = "5-hour".to_owned();
        bench.fake.say(EventKind::Paused {
            window,
            until_ms,
            auto_resume: true,
            tries_again: false,
        });
        bench.fake.say(finished(TurnEnd::Interrupted));
        let paused = bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        assert_eq!(paused.mark(), Mark::Paused);
        assert_eq!(bench.fake.heard(), ["send one"], "held while paused");
        bench.started().await;
        assert!(now_ms() >= until_ms);
        assert_eq!(bench.fake.heard(), ["send one", "send two"]);
    }

    fn runs_out(bench: &Bench, until_ms: u64) {
        bench.fake.say(EventKind::Paused {
            window: String::new(),
            until_ms,
            auto_resume: true,
            tries_again: true,
        });
        bench.fake.say(finished(TurnEnd::Interrupted));
    }

    #[tokio::test]
    async fn a_limit_that_doesnt_say_when_it_resets_is_tried_until_it_works() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        for _ in 0..3 {
            runs_out(&bench, now_ms() + 50);
            bench.started().await;
            let heard = bench.fake.heard().pop().unwrap();
            assert!(heard.contains("may have reset. Carry on"), "{heard}");
        }
        assert_eq!(bench.fake.heard().len(), 4);

        runs_out(&bench, now_ms() + 3_600_000);
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        bench.tell(thread, "news").await;
        assert_eq!(bench.fake.heard().len(), 4, "only a person hurries it");
        bench.say_as_a_person(thread, "try now").await;
        bench.started().await;
        assert_eq!(bench.fake.heard()[4], "send news+try now");
        assert_eq!(bench.finish().await.mark(), Mark::Idle);
    }

    fn needs_sign_in(kind: &EventKind) -> bool {
        matches!(kind, EventKind::SignInNeeded { .. })
    }

    fn sign_in_dies(bench: &Bench) {
        let say = bench.fake.0.lock().unwrap().say.clone().unwrap();
        say.send(Output::SignedOut).unwrap();
        let over = finished(TurnEnd::Interrupted);
        say.send(Output::Event(over)).unwrap();
    }

    #[tokio::test]
    async fn a_dead_sign_in_holds_the_thread_until_it_works_again() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        sign_in_dies(&bench);
        let held = bench.until(needs_sign_in).await;
        assert_eq!(held.mark(), Mark::NeedsYou);
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        bench.worker.wake(thread, "news".into()).await.unwrap();
        assert_eq!(bench.fake.heard(), ["send one"], "news doesn't wake it");

        let profile = held.profile;
        bench
            .worker
            .signed_in(BTreeSet::from([ProfileId::made_at(9)]));
        bench.worker.signed_in(BTreeSet::from([profile]));
        bench.started().await;
        assert!(bench.fake.heard()[1].starts_with("send news"));
        assert_eq!(bench.worker.summary(thread).unwrap().sign_in, None);
        assert_eq!(bench.fake.0.lock().unwrap().launches.len(), 2);
    }

    #[tokio::test]
    async fn a_message_nobody_was_signed_in_to_read_waits_for_the_sign_in() {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().signed_out = true;
        let thread = bench.thread("one").await;
        let held = bench.until(needs_sign_in).await;
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        assert!(!bench.worker.summary(thread).unwrap().running);
        assert!(bench.fake.heard().is_empty());
        bench.tell(thread, "two").await;

        bench.fake.0.lock().unwrap().signed_out = false;
        bench.worker.signed_in(BTreeSet::from([held.profile]));
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one+two"]);
        let made = bench.fake.0.lock().unwrap().launches.clone();
        assert_eq!(made, [None, None], "there was no session to carry on");
    }

    #[tokio::test]
    async fn an_agent_that_steers_at_once_gets_a_message_in_the_middle_of_a_step() {
        let mut bench = Bench::new();
        {
            let mut script = bench.fake.0.lock().unwrap();
            (script.steerable, script.steers_at_once) = (true, true);
        }
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.tell(thread, "two").await;
        let is_delivered = |kind: &EventKind| matches!(kind, EventKind::Delivered { .. });
        let summary = bench.until(is_delivered).await;
        assert!(summary.running, "it's still the same turn");
        assert_eq!(bench.fake.heard(), ["send one", "steer two"]);
    }

    #[tokio::test]
    async fn a_model_the_running_agent_is_too_old_for_starts_a_newer_one() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        let choice = |model: &str| ModelChoice {
            model: model.into(),
            effort: None,
        };
        for (model, launches) in [("same-agent", 1), ("newer", 2)] {
            bench.started().await;
            bench.fake.say(finished(TurnEnd::Finished));
            bench
                .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
                .await;
            bench.fake.0.lock().unwrap().too_old_for = Some("newer".into());
            bench.worker.choose(thread, choice(model)).await.unwrap();
            let again = vec![Block::text(model)];
            bench.worker.send(thread, again, None).await.unwrap();
            bench.started().await;
            let made = bench.fake.0.lock().unwrap().launches.clone();
            assert_eq!(made.len(), launches, "{model}");
            bench.fake.say(EventKind::TurnStarted);
        }
        let made = bench.fake.0.lock().unwrap().launches.clone();
        assert_eq!(
            made[1].as_deref(),
            Some("session-1"),
            "it goes on from there"
        );
        let log = bench.worker.after(thread, 0, 100).unwrap();
        let notes = log.iter().filter_map(|event| match &event.kind {
            EventKind::Note { text } => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(notes.collect::<Vec<_>>(), ["Yours is too old."]);
    }

    #[tokio::test]
    async fn one_dead_sign_in_is_told_once_and_a_message_tries_it_again() {
        let mut bench = Bench::new();
        bench.thread("one").await;
        bench.started().await;
        sign_in_dies(&bench);
        let mut seen = vec![];
        bench
            .until(|kind| {
                seen.push(kind.clone());
                matches!(kind, EventKind::TurnFinished { .. })
            })
            .await;
        let two = bench.thread("two").await;
        bench.started().await;
        sign_in_dies(&bench);
        bench
            .until(|kind| {
                seen.push(kind.clone());
                matches!(kind, EventKind::TurnFinished { .. })
            })
            .await;
        let told = seen.iter().filter_map(|kind| match kind {
            EventKind::SignInNeeded { told, .. } => Some(*told),
            _ => None,
        });
        assert_eq!(told.collect::<Vec<_>>(), [false, true]);

        let mut updates = bench.worker.updates();
        let person = Some(DeviceId::made_at(1));
        let again = vec![Block::text("again")];
        bench.worker.send(two, again, person).await.unwrap();
        bench.started().await;
        bench.fake.say(finished(TurnEnd::Finished));
        let works = async {
            loop {
                if let Update::SignIn { works, .. } = updates.recv().await.unwrap() {
                    return works;
                }
            }
        };
        assert!(
            tokio::time::timeout(Duration::from_secs(5), works)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn you_can_say_not_to_resume() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let until_ms = now_ms() + 150;
        bench.fake.say(EventKind::Paused {
            window: "w".into(),
            until_ms,
            auto_resume: true,
            tries_again: false,
        });
        bench.fake.say(finished(TurnEnd::Interrupted));
        bench
            .until(|kind| matches!(kind, EventKind::Paused { .. }))
            .await;
        bench.worker.dont_resume(thread).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Paused);
        assert_eq!(bench.fake.heard(), ["send one"]);

        bench.tell(thread, "news").await;
        assert_eq!(bench.fake.heard(), ["send one"], "only a person starts it");
        bench.say_as_a_person(thread, "go on").await;
        bench.started().await;
        assert_eq!(bench.fake.heard()[1], "send news+go on");
    }

    #[tokio::test]
    async fn a_restart_ends_the_cut_off_turn_and_keeps_the_queue() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.tell(thread, "two").await;
        bench.restart();
        bench.started().await;
        assert_eq!(
            bench.fake.heard(),
            ["send one", "send two"],
            "'one' isn't run twice"
        );
        let launches = bench.fake.0.lock().unwrap().launches.clone();
        assert_eq!(
            launches,
            [None, Some("session-1".into())],
            "resumes the same conversation"
        );
        let log = bench.worker.after(thread, 0, 100).unwrap();
        assert!(log.iter().any(|event| matches!(
            &event.kind,
            EventKind::TurnFinished {
                end: TurnEnd::Failed { .. },
                ..
            }
        )));
    }

    #[tokio::test]
    async fn stopping_says_what_happened_and_starts_nothing_new() {
        let mut bench = Bench::new();
        let idle = bench.thread("zero").await;
        bench.started().await;
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.tell(thread, "two").await;
        bench.worker.stop().await;
        let end = |thread| {
            let log = bench.worker.after(thread, 0, 100).unwrap().into_iter();
            let ends = log.filter_map(|event| match event.kind {
                EventKind::TurnFinished { end, .. } => Some(end),
                _ => None,
            });
            ends.collect::<Vec<_>>()
        };
        assert_eq!(
            (end(idle), end(thread)),
            (vec![TurnEnd::Finished], vec![cut_off()])
        );
        assert_eq!(
            bench.fake.heard().len(),
            2,
            "'two' waits for mehd to come back"
        );
        bench.restart();
        bench.started().await;
        assert_eq!(bench.fake.heard().last().unwrap(), "send two");
    }

    #[tokio::test]
    async fn an_agent_that_will_not_start_says_why_and_can_be_retried() {
        let mut bench = Bench::new();
        bench.fake.0.lock().unwrap().broken = true;
        let thread = bench.thread("one").await;
        let failed = bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        assert_eq!(failed.mark(), Mark::Failed);
        bench.fake.0.lock().unwrap().broken = false;
        bench.worker.rename(thread, "Uno".into()).await.unwrap();
        assert_eq!(bench.fake.heard(), [""; 0], "only a message tries again");
        bench.tell(thread, "again").await;
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one+again"]);
    }

    #[tokio::test]
    async fn a_question_is_answered_once() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let (id, device) = (QuestionId::made_at(1), DeviceId::made_at(1));
        let (question, choices) = ("Which?".to_owned(), vec![]);
        bench.fake.say(EventKind::Asked {
            id,
            question,
            choices,
            pick: None,
        });
        bench
            .until(|kind| matches!(kind, EventKind::Asked { .. }))
            .await;
        let answer = || bench.worker.answer(thread, id, "A".into(), device);
        let (first, second) = tokio::join!(answer(), answer());
        assert!(
            first.is_ok() != second.is_ok(),
            "two devices answering: one wins"
        );
        assert_eq!(bench.fake.heard(), ["send one", "answer A"]);
        assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Running);
    }

    #[tokio::test]
    async fn a_new_folder_is_set_up_before_the_agent_starts() {
        let mut bench = Bench::new();
        std::fs::write(bench.dir.join("repo/.env"), "KEY=1").unwrap();
        bench.setup = Setup {
            script: Some("cat .env > seen; echo port=$PORT >> seen".into()),
            copy: vec![".env".into(), "missing".into()],
            cleanup: None,
        };
        let thread = bench.thread("one").await;
        let done = |kind: &EventKind| matches!(kind, EventKind::Step(step) if step.status == StepStatus::Done);
        assert_eq!(
            bench.until(done).await.mark(),
            Mark::Running,
            "it counts as work"
        );
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one"]);
        let local = bench.worker.local(thread).unwrap();
        let seen = std::fs::read_to_string(local.worktree.path.join("seen")).unwrap();
        assert_eq!(seen, format!("KEY=1port={}\n", local.port.unwrap()));
        assert_eq!(local.setup, None, "only once");
    }

    #[tokio::test]
    async fn a_folder_that_comes_back_is_set_up_again() {
        let mut bench = Bench::new();
        bench.setup.script = Some("echo ready > .git-ignored; git config core.excludesFile $PWD/no; echo .git-ignored > no; echo no >> no".into());
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.started().await;
        let worker = bench.worker.clone();
        let made = worker
            .local(thread)
            .unwrap()
            .worktree
            .path
            .join(".git-ignored");
        assert!(made.exists());
        worker.archive(thread, Archived::ByHand).await.unwrap();
        let cleaned = worker.clean(thread, None, None).await.unwrap();
        assert_eq!(cleaned, Cleanup::Removed);
        assert!(!made.exists());

        bench.tell(thread, "two").await;
        bench.started().await;
        bench.started().await;
        assert!(made.exists());
        assert_eq!(bench.fake.heard(), ["send one", "send two"]);
    }

    #[tokio::test]
    async fn a_setup_script_can_be_stopped() {
        let mut bench = Bench::new();
        bench.setup.script = Some("[ -e go ] || sleep 600".into());
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.worker.interrupt(thread).await.unwrap();
        let summary = bench.worker.summary(thread).unwrap();
        assert_eq!((summary.running, summary.mark()), (false, Mark::Idle));
        assert_eq!(bench.fake.heard(), [""; 0]);

        let folder = bench.worker.local(thread).unwrap().worktree.path;
        std::fs::write(folder.join("go"), "").unwrap();
        bench.tell(thread, "two").await;
        bench
            .until(|kind| matches!(kind, EventKind::Step(step) if step.status == StepStatus::Done))
            .await;
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one+two"]);
    }

    async fn appears(file: &Path) {
        for _ in 0..500 {
            if file.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} never appeared", file.display());
    }

    async fn passes(time: Duration) {
        tokio::time::pause();
        tokio::time::advance(time).await;
        tokio::time::resume();
    }

    fn says(kind: &EventKind, words: &str) -> bool {
        matches!(kind, EventKind::Note { text } if text.contains(words))
    }

    #[tokio::test]
    async fn a_setup_script_that_hangs_is_stopped_and_the_agent_starts() {
        let mut bench = Bench::new();
        bench.setup.script = Some("echo fetching; touch began; sleep 600".into());
        let thread = bench.thread("one").await;
        bench.started().await;
        let folder = bench.worker.local(thread).unwrap().worktree.path;
        appears(&folder.join("began")).await;
        passes(SETUP_LIMIT).await;
        bench
            .until(
                |kind| matches!(kind, EventKind::Step(step) if step.status == StepStatus::Failed),
            )
            .await;
        bench.started().await;
        let heard = bench.fake.heard();
        assert!(heard[0].contains("after 30 minutes"), "{heard:?}");
        assert!(heard[0].contains("fetching"), "{heard:?}");
    }

    #[tokio::test]
    async fn a_setup_script_can_leave_something_running() {
        let mut bench = Bench::new();
        bench.setup.script = Some("sleep 600 & echo $! > left".into());
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.started().await;
        assert_eq!(bench.fake.heard(), ["send one"]);
        let folder = bench.worker.local(thread).unwrap().worktree.path;
        let left = std::fs::read_to_string(folder.join("left")).unwrap();
        let signal = Process::new("kill").args(["-0", left.trim()]).status();
        assert!(signal.unwrap().success(), "it's still running");
        bench.worker.delete(thread).await.unwrap();
    }

    async fn archived(bench: &mut Bench) -> (ThreadId, PathBuf) {
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.finish().await;
        let archive = bench.worker.archive(thread, Archived::ByHand);
        archive.await.unwrap();
        let folder = bench.worker.local(thread).unwrap().worktree.path;
        (thread, folder)
    }

    #[tokio::test]
    async fn a_cleanup_script_that_hangs_is_stopped_and_not_run_again_at_once() {
        let mut bench = Bench::new();
        let (thread, folder) = archived(&mut bench).await;
        let began = bench.dir.join("began");
        let hangs = format!("echo x >> {}; sleep 600", began.display());
        let worker = bench.worker.clone();
        let script = Some(hangs.clone());
        let cleaning = tokio::spawn(async move { worker.clean(thread, script, None).await });
        appears(&began).await;
        passes(CLEANUP_LIMIT).await;
        assert_eq!(cleaning.await.unwrap().unwrap(), Cleanup::Kept);
        bench
            .until(|kind| says(kind, "cleanup script failed") && says(kind, "after 5 minutes"))
            .await;
        assert!(folder.exists());

        let again = bench.worker.clean(thread, Some(hangs), None).await;
        assert_eq!(again.unwrap(), Cleanup::Kept);
        assert_eq!(std::fs::read_to_string(&began).unwrap(), "x\n", "ran once");
        let fixed = bench.worker.clean(thread, Some("true".into()), None).await;
        assert_eq!(fixed.unwrap(), Cleanup::Removed, "a new script is tried");
        assert!(!folder.exists());
    }

    #[tokio::test]
    async fn a_message_doesnt_wait_for_a_cleanup_script() {
        let mut bench = Bench::new();
        let (thread, folder) = archived(&mut bench).await;
        let began = bench.dir.join("began");
        let hangs = format!("touch {}; sleep 600", began.display());
        let worker = bench.worker.clone();
        let cleaning = tokio::spawn(async move { worker.clean(thread, Some(hangs), None).await });
        appears(&began).await;
        bench.tell(thread, "two").await;
        bench.started().await;
        assert_eq!(cleaning.await.unwrap().unwrap(), Cleanup::Kept);
        assert_eq!(bench.fake.heard(), ["send one", "send two"]);
        assert!(folder.exists());
    }

    fn fill_the_disk(bench: &Bench) {
        bench.worker.shared.store.with(|store| store.fill());
    }

    async fn make_room(bench: &Bench, thread: ThreadId) {
        let store = &bench.worker.shared.store;
        store.with(|store| store.limit(1_000_000));
        for _ in 0..200 {
            if !bench.worker.summary(thread).unwrap().running {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            passes(WRITE_AGAIN).await;
        }
        panic!("it never caught up");
    }

    fn says_the_disk_is_full(kind: &EventKind) -> bool {
        matches!(kind, EventKind::TurnFinished { end: TurnEnd::Failed { error }, .. }
            if error.contains("disk on this device is full"))
    }

    fn long_words() -> EventKind {
        EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("words ".repeat(2000))],
        }
    }

    #[tokio::test]
    async fn a_full_disk_stops_the_turn_and_nothing_said_is_lost() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.tell(thread, "two").await;
        fill_the_disk(&bench);
        let words = long_words();
        bench.fake.say(words.clone());
        let content = vec![Block::text("three ".repeat(2000))];
        let sent = bench.worker.send(thread, content, None).await;
        assert_eq!(sent.unwrap_err().to_string(), "the disk is full");

        make_room(&bench, thread).await;
        bench.until(|kind| *kind == words).await;
        let summary = bench.until(says_the_disk_is_full).await;
        assert_eq!(summary.mark(), Mark::Failed);
        assert_eq!(bench.fake.heard(), ["send one"], "it waits for you");

        bench.tell(thread, "three").await;
        bench.started().await;
        assert_eq!(bench.fake.heard()[1], "send two+three");
    }

    #[tokio::test]
    async fn a_turn_that_ended_on_a_full_disk_still_ends() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        fill_the_disk(&bench);
        bench.fake.say(long_words());
        bench.fake.say(finished(TurnEnd::Finished));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(bench.worker.summary(thread).unwrap().running);
        make_room(&bench, thread).await;
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        assert!(!bench.worker.summary(thread).unwrap().running);
    }

    #[tokio::test]
    async fn mehd_starts_with_a_full_disk() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let store = Store::open(&bench.dir.join("threads.db")).unwrap();
        store.fill();
        bench.worker = Worker::start(store, Arc::new(bench.fake.clone())).unwrap();
        bench.updates = bench.worker.updates();
        make_room(&bench, thread).await;
        assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Failed);
        bench.worker.delete(thread).await.unwrap();
    }

    #[tokio::test]
    async fn a_full_disk_uses_up_what_was_kept_for_it() {
        let mut bench = Bench::new();
        let spare = Spare::beside(&bench.dir.join("threads.db"));
        spare.keep().unwrap();
        bench.thread("one").await;
        bench.started().await;
        fill_the_disk(&bench);
        bench.fake.say(long_words());
        for _ in 0..200 {
            if !bench.dir.join("spare").exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it was kept");
    }

    #[tokio::test]
    async fn the_agent_hears_why_setup_failed() {
        let mut bench = Bench::new();
        bench.setup.script = Some("echo no such package >&2; exit 3".into());
        bench.thread("one").await;
        bench.started().await;
        bench.started().await;
        let heard = bench.fake.heard();
        assert!(heard[0].starts_with("send one+<meh-note>"), "{heard:?}");
        assert!(heard[0].contains("no such package"), "{heard:?}");
    }

    #[tokio::test]
    async fn a_tools_question_is_answered_with_a_message() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let ask = || {
            let (question, choices) = ("Which?".to_owned(), vec!["A".to_owned()]);
            bench.worker.ask_user(thread, question, choices, Some(0))
        };
        ask().await.unwrap();
        let asked = bench.worker.summary(thread).unwrap();
        assert_eq!(asked.mark(), Mark::NeedsYou);
        assert!(matches!(ask().await, Err(WorkerError::AlreadyAsking)));
        let question = asked.question.unwrap();
        let device = DeviceId::made_at(1);
        let answer = || bench.worker.answer(thread, question, "A".into(), device);
        answer().await.unwrap();
        assert!(answer().await.is_err(), "only once");
        assert_eq!(bench.fake.heard(), ["send one"], "it's still busy");
        bench.fake.say(finished(TurnEnd::Finished));
        bench.started().await;
        let expected = "send The person answered your question \"Which?\": A";
        assert_eq!(bench.fake.heard()[1], expected);

        let (question, choices) = ("And?".to_owned(), vec![]);
        let ask = bench.worker.ask_user(thread, question, choices, None);
        ask.await.unwrap();
        bench.worker.interrupt(thread).await.unwrap();
        let stopped = bench
            .until(|kind| *kind == finished(TurnEnd::Interrupted))
            .await;
        assert_eq!(stopped.mark(), Mark::Idle, "stopping withdraws it");
    }

    #[tokio::test]
    async fn a_question_comes_after_what_led_up_to_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        for n in 0..30 {
            bench.fake.say(EventKind::AgentMessage {
                id: MessageId::made_at(n),
                content: vec![Block::text(format!("Reason {n}"))],
            });
        }
        let ask = bench.worker.ask_user(thread, "Which?".into(), vec![], None);
        ask.await.unwrap();
        let mut said = 0;
        bench
            .until(|kind| {
                said += usize::from(matches!(kind, EventKind::AgentMessage { .. }));
                matches!(kind, EventKind::Asked { .. })
            })
            .await;
        assert_eq!(said, 30);
    }

    #[tokio::test]
    async fn a_question_outlives_a_turn_that_finished() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let is_over = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
        for question in ["Which?", "Which one?"] {
            let choices = vec!["A".into()];
            let ask = bench
                .worker
                .ask_user(thread, question.into(), choices, None);
            ask.await.unwrap();
            bench.fake.say(finished(TurnEnd::Finished));
            assert_eq!(bench.until(is_over).await.mark(), Mark::NeedsYou);
        }
        bench.restart();
        let question = bench.worker.summary(thread).unwrap().question.unwrap();
        let device = DeviceId::made_at(1);
        let answer = |id| bench.worker.answer(thread, id, "A".into(), device);
        answer(question).await.unwrap();
        assert!(answer(question).await.is_err());
        bench.started().await;
        assert_eq!(
            bench.fake.heard()[1..],
            ["send The person answered your question \"Which one?\": A"]
        );
        assert_eq!(bench.worker.summary(thread).unwrap().mark(), Mark::Running);
    }

    #[tokio::test]
    async fn notes_go_with_the_next_message() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        bench
            .worker
            .note(thread, "#482 was approved.".into())
            .await
            .unwrap();
        assert_eq!(bench.fake.heard().len(), 1, "a note alone doesn't wake it");
        bench.tell(thread, "two").await;
        bench.started().await;
        let expected = "send two+<meh-note>\n#482 was approved.\n</meh-note>";
        assert_eq!(bench.fake.heard()[1], expected);
    }

    #[tokio::test]
    async fn old_news_comes_before_what_wakes_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        let passed = "Both checks passed.".to_owned();
        bench.worker.note(thread, passed).await.unwrap();
        let failed = "Checks failed: test.".to_owned();
        bench.worker.wake(thread, failed).await.unwrap();
        bench.started().await;
        let expected = "send <meh-note>\nBoth checks passed.\n</meh-note>+Checks failed: test.";
        assert!(bench.fake.heard()[1].starts_with(expected));
    }

    #[tokio::test]
    async fn a_turn_nobody_asked_for_may_end_without_a_reply() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let is_over = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
        let say = |text: &str| EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text(text)],
        };
        let nothing = |bench: &Bench| bench.worker.had_nothing_for_you(thread).unwrap();
        bench.fake.say(say(NOTHING_FOR_YOU));
        bench.fake.say(finished(TurnEnd::Finished));
        bench.until(is_over).await;
        assert!(!nothing(&bench), "you asked for this one");
        assert_eq!(bench.fake.heard(), ["send one"]);

        for (said, is_nothing) in [
            (None, true),
            (Some("**Nothing for you**"), true),
            (Some("It's merged."), false),
        ] {
            bench.worker.wake(thread, "news".into()).await.unwrap();
            bench.started().await;
            let heard = bench.fake.heard().pop().unwrap();
            assert_eq!(heard, format!("send news\n\n{NOBODY_ASKED}"));
            if let Some(said) = said {
                bench.fake.say(say(said));
            }
            bench.fake.say(finished(TurnEnd::Finished));
            bench.until(is_over).await;
            assert_eq!(nothing(&bench), is_nothing, "{said:?}");
        }
    }

    #[tokio::test]
    async fn news_that_waited_isnt_lost_when_you_say_something_first() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        bench.fake.say(finished(TurnEnd::Finished));
        bench
            .until(|kind| matches!(kind, EventKind::TurnFinished { .. }))
            .await;
        while !bench.worker.hold_turns() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        for news in ["It failed.", "It has conflicts."] {
            bench.worker.wake(thread, news.into()).await.unwrap();
        }
        bench.tell(thread, "two").await;
        assert_eq!(bench.fake.heard(), ["send one"]);
        bench.worker.let_turns();
        bench.started().await;
        let expected = "send two+<meh-note>\nIt failed.\n\nIt has conflicts.\n</meh-note>";
        assert_eq!(bench.fake.heard()[1], expected);
    }

    #[tokio::test]
    async fn an_archived_folder_goes_only_when_nothing_is_lost_and_comes_back() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let (worker, tree) = (
            bench.worker.clone(),
            bench.worker.local(thread).unwrap().worktree,
        );
        assert_eq!(
            worker.clean(thread, None, None).await.unwrap(),
            Cleanup::Kept,
            "still in use"
        );
        worker.archive(thread, Archived::ByHand).await.unwrap();
        let summary = worker.summary(thread).unwrap();
        assert_eq!(
            (summary.archived, summary.running),
            (Some(Archived::ByHand), false)
        );

        std::fs::write(tree.path.join("work.txt"), "unsaved").unwrap();
        assert_eq!(
            worker.clean(thread, None, None).await.unwrap(),
            Cleanup::Kept
        );
        assert!(tree.path.join("work.txt").exists());
        std::fs::remove_file(tree.path.join("work.txt")).unwrap();
        assert_eq!(
            worker.clean(thread, None, None).await.unwrap(),
            Cleanup::Removed
        );
        assert!(!tree.path.exists());

        bench.tell(thread, "two").await;
        bench.started().await;
        assert!(tree.path.exists(), "a message brings it back");
        assert_eq!(worker.summary(thread).unwrap().archived, None);
    }

    #[tokio::test]
    async fn deleting_stops_the_agent_and_leaves_the_branch() {
        let mut bench = Bench::new();
        let thread = bench.thread("one").await;
        bench.started().await;
        let tree = bench.worker.local(thread).unwrap().worktree;
        std::fs::write(tree.path.join("work.txt"), "unsaved").unwrap();
        bench.worker.delete(thread).await.unwrap();
        assert!(!tree.path.exists());
        assert!(bench.worker.summary(thread).is_err());
        assert!(
            bench
                .worker
                .send(thread, vec![Block::text("x")], None)
                .await
                .is_err()
        );
        let branch = format!("git rev-parse --verify {}", tree.branch);
        let mut git = Process::new("sh");
        git.args(["-c", &branch])
            .current_dir(bench.dir.join("repo"));
        assert!(git.output().unwrap().status.success());
    }
}
