mod actor;
mod elicitation;
mod output;
pub mod plans;
pub mod setups;
mod slots;
pub mod suggestions;
mod trails;

pub use crate::habitat::UnsavedPolicy;
pub use actor::recovery::had_active_work;

use crate::{
    adapter::Catalog,
    git::GitError,
    habitat::{
        self, CommitStatsCursor, CommitStatsResult, Folder, Habitat, HabitatLocation, Host,
        NewSandbox, NewWorktree, Repo, RepoLookup, Worktree, sandbox::Sandbox,
    },
    local_device::SessionPlace,
    log_error, now_ms, repository,
    runner::{Attached, CloseWhen, RunId, Runtime, ScriptKind},
    store::{
        Local, Reader, Reads, SavedOutcome, SavedToolCall, Store, StoreError,
        connector_names::Names,
        find::Logged,
        inbox::{Body, Id, Item, Letter, Letters, NewItem, Told},
        server_names::ServerNames,
        sessions::Left,
    },
};
use meh_daemon_common::{
    blocking_mutex::BlockingMutex,
    files::Files,
    keyed_lock::KeyedLock,
    media::{Found, Media},
    thread_validation::{ThreadValidationError, validate_initial_message},
};
use meh_link::{
    api::{
        Asks, Finished, Hidden, ThreadCommand, TurnPage,
        permissions::PermissionOutcome,
        threads::{FoundInThread, SearchThreads, Version},
        usage::TurnUsed,
    },
    placement::NOT_IN_A_PROJECT,
    search::Hit,
    shared::{Setup, limits::SystemLimits},
    system_load::usual_turns,
};
use meh_proto::{
    compact_events::Turn,
    content::Block,
    event::{
        Archived, CutOff, Event, EventKind, EventOutcome, Live, ModelChoice, Offer, SecretRequest,
        Sender, StepMcp, SuggestionEnd, Usage, Wait,
    },
    excerpt,
    extension::ExtensionMetadata,
    goal::GoalEnd,
    id::{
        BlobId, DeviceId, EditId, EventSubscriptionId, MessageId, PermissionId, ProfileId,
        ProjectId, QuestionId, SecretRequestId, SpaceId, SuggestionId, ThreadId, WaitId,
    },
    pr::PrDetail,
    quota::Reading,
    thread::{Summary, ThreadTarget, WaitsForYou},
};
use meh_thread::{ClientCursor, ExternalUpdate, ItsPullRequest, MOST_WAITS, Others, would_end};
use slots::{Room, Slots};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError, RwLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};

#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    #[error(transparent)]
    Refuses(#[from] ThreadValidationError),
    #[error(transparent)]
    Store(StoreError),
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("{0}")]
    Agent(String),
    #[error("nothing is running")]
    NotRunning,
    #[error("that request was already answered or withdrawn")]
    NoSecretRequest,
    #[error(
        "a secret's name is letters, digits and _, at most {} of them",
        SecretRequest::LONGEST_NAME
    )]
    NoName,
    #[error("a secret stays for 1 to {} minutes", SecretRequest::MOST_MINUTES)]
    NoTime,
    #[error("only the person can answer that question")]
    OnlyThePerson,
    #[error("that suggestion was already started, dismissed or withdrawn")]
    NoSuggestion,
    #[error("this thread has stopped")]
    Gone,
    #[error("this thread was deleted")]
    Deleted,
    #[error("this thread isn't archived anymore, or was archived again")]
    ArchivedAgain,
    #[error("ask one question at a time: the last one hasn't been answered yet")]
    AlreadyAsking,
    #[error("an unattended automation run cannot ask the user for input or secrets")]
    Unattended,
    #[error("the agent has already taken that message")]
    Taken,
    #[error("the person named that thread, so its title stays")]
    NamedByThePerson,
    #[error("this thread has no open goal, so there's nothing to update")]
    NoGoal,
    #[error("the goal is another one by now. Its name is {name}:\n\n{text}")]
    AnotherGoal { name: String, text: String },
    #[error(
        "the person said nothing since you last went on with the goal, so it can't be dropped. If \
         you can't get any further, use the status blocked"
    )]
    NobodyDroppedIt,
    #[error("the person paused this goal, so there's nothing to say about it until they resume it")]
    GoalIsPaused,
    #[error("this thread is already waiting for {MOST_WAITS} things")]
    TooManyWaits,
    #[error("{NOT_IN_A_PROJECT}")]
    NotInAProject,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl From<StoreError> for WorkerError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Taken => Self::Taken,
            error => Self::Store(error),
        }
    }
}

async fn outdated(repo: PathBuf, pr: &PrDetail) -> Result<Option<String>> {
    let (branch, head) = (pr.branch.clone(), pr.head.clone());
    let find = move || repository::has_pushed_since(&repo, &branch, &head).then_some(head);
    Ok(meh_telemetry::blocking(find).await?)
}

impl From<tokio::task::JoinError> for WorkerError {
    fn from(_: tokio::task::JoinError) -> Self {
        Self::Gone
    }
}

type Result<T> = std::result::Result<T, WorkerError>;

const MOST_TURNS: &str = "most_turns";
const FIXES_ITSELF: &str = "fixes_pull_requests";
const AGENTS_OFF: &str = "agents_off";

#[derive(Clone, Debug)]
pub enum Update {
    Event {
        thread: ThreadId,
        target: ThreadTarget,
        event: Event,
        summary: Box<Summary>,
    },
    Summary {
        thread: ThreadId,
        target: ThreadTarget,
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
        thread: ThreadId,
        profile: ProfileId,
        works: bool,
    },
    NeedsTitle {
        thread: ThreadId,
    },
    CommitsCounted,
    BranchNamed {
        thread: ThreadId,
    },
    Gone {
        thread: ThreadId,
    },
    SetupsChanged,
}

pub struct NewThread {
    pub id: ThreadId,
    pub title: Option<String>,
    pub target: ThreadTarget,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub repo: PathBuf,
    pub is_chat: bool,
    pub opens: Option<HabitatLocation>,
    pub root: PathBuf,
    pub from: String,
    pub sandbox: Option<NewSandbox>,
    pub parent: Option<ThreadId>,
    pub sender: Option<Sender>,
    pub artifact: Option<meh_proto::artifact::ArtifactMessageOrigin>,
    pub message: Option<MessageId>,
    pub content: Vec<Block>,
    pub device: Option<DeviceId>,
    pub setup: Setup,
    pub notes: ExtensionMetadata,
    pub not_fetched: Option<String>,
    pub automation: Option<meh_link::api::automations::AutomationRunContext>,
}

pub struct OnlyStart(#[expect(dead_code, reason = "held")] tokio::sync::OwnedMutexGuard<()>);

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub id: Option<MessageId>,
    pub content: Vec<Block>,
    pub device: Option<DeviceId>,
    pub from: Option<Sender>,
    pub artifact: Option<meh_proto::artifact::ArtifactMessageOrigin>,
    pub seen: Option<ClientCursor>,
    pub settles_new_task: bool,
    pub reply_to: Option<meh_proto::event::ReplyTo>,
}

impl Said {
    pub fn new(content: Vec<Block>, device: Option<DeviceId>) -> Self {
        Self {
            id: None,
            content,
            device,
            from: None,
            artifact: None,
            seen: None,
            settles_new_task: false,
            reply_to: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cleanup {
    Removed,
    RemovedInPart(String),
    Kept,
}

pub struct AskedPermission {
    pub permission: Option<PermissionId>,
    pub note: String,
    pub outcome: Option<PermissionOutcome>,
    pub tool_call: Option<SavedToolCall>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArrivedEvents {
    pub subscription: EventSubscriptionId,
    pub connector: String,
    pub event: String,
    pub outcome: EventOutcome,
}

enum Command {
    Send {
        id: Option<MessageId>,
        content: Vec<Block>,
        device: Option<DeviceId>,
        from: Option<Sender>,
        artifact: Option<meh_proto::artifact::ArtifactMessageOrigin>,
        seen: Option<ClientCursor>,
        settles_new_task: bool,
        reply_to: Option<meh_proto::event::ReplyTo>,
        traceparent: Option<String>,
    },
    Edit {
        message: MessageId,
        content: Vec<Block>,
        edit: Option<EditId>,
    },
    Remove(MessageId),
    BeginEdit {
        message: MessageId,
        edit: EditId,
    },
    LeaveEdit {
        message: MessageId,
        edit: EditId,
    },
    SendPaused(MessageId),
    Move {
        message: MessageId,
        before: Option<MessageId>,
    },
    ToolDone,
    Stop(WaitsForYou),
    Interrupt {
        messages: Vec<MessageId>,
        keeps_what_runs: bool,
    },
    Answer {
        question: QuestionId,
        answer: String,
        device: DeviceId,
        from: Option<Sender>,
        splits_off: Option<EventKind>,
    },
    Elicit(elicitation::Form),
    DismissQuestion(QuestionId),
    GiveSecret {
        request: SecretRequestId,
        value: Option<Hidden>,
        device: DeviceId,
    },
    Choose(ModelChoice),
    Rename(String),
    RenameAsThread(String),
    Suggest(String),
    Tell {
        events: Vec<EventKind>,
        item: NewItem,
    },
    Know(ExternalUpdate),
    TakeEvents(ArrivedEvents),
    Wait {
        waits: Vec<Wait>,
        tool_call: Option<SavedToolCall>,
    },
    CancelWait(WaitId),
    ChangeGoal(ThreadCommand),
    UpdateGoal {
        name: String,
        end: Option<GoalEnd>,
        note: String,
        tool_call: Option<SavedToolCall>,
    },
    StopTask(String),
    DontResume(Option<u64>),
    SetParent(Option<Sender>),
    Renew,
    AskedPermission(AskedPermission),
    SaveOutcome(SavedOutcome),
    FinishOutcome {
        permission: PermissionId,
        not_ready: Vec<String>,
    },
    Ready,
    Ask {
        question: String,
        choices: Vec<String>,
        pick: Option<usize>,
        offer: Option<Offer>,
        tool_call: Option<SavedToolCall>,
    },
    AskSecret {
        name: String,
        why: String,
        minutes: u32,
        tool_call: Option<SavedToolCall>,
    },
    PlanStart {
        key: String,
        person: DeviceId,
        done: oneshot::Sender<ThreadId>,
    },
    ClearPlannedStart(String),
    EndSuggestion {
        id: SuggestionId,
        end: SuggestionEnd,
        tool_call: Option<SavedToolCall>,
    },
    Record {
        kind: EventKind,
        auto_wait: Option<Wait>,
        tool_call: Option<SavedToolCall>,
    },
    SaveToolCall(SavedToolCall),
    NoteSpaceInputsSeen(u64),
    WaitSaved {
        run_id: RunId,
        seq: u64,
    },
    #[cfg(test)]
    CloseAgentForHandoff {
        done: oneshot::Sender<actor::AgentGone>,
    },
    #[cfg(test)]
    HandOff {
        account: ProfileId,
        choice: ModelChoice,
        note: Option<String>,
        done: oneshot::Sender<std::result::Result<(), String>>,
    },
    Pin(bool),
    Read(u64),
    Unread(Option<String>),
    Archive(Archived),
    ArchiveAsThread(Sender),
    Expire {
        archived_at_ms: u64,
    },
    Restore(oneshot::Sender<Result<()>>),
    Clean {
        cleanup: Option<String>,
        unsaved_policy: UnsavedPolicy,
        done: oneshot::Sender<Result<Cleanup>>,
    },
    Forget,
    Delete,
    Quit,
    Detach,
    Settle,
}

impl Command {
    fn if_expired(&self) -> Option<Result<()>> {
        match self {
            Self::Pin(_)
            | Self::Read(_)
            | Self::Rename(_)
            | Self::Archive(_)
            | Self::ArchiveAsThread(_)
            | Self::Clean { .. }
            | Self::Forget
            | Self::Delete
            | Self::Quit => None,
            Self::Know(_)
            | Self::ToolDone
            | Self::Ready
            | Self::Renew
            | Self::SaveOutcome(_)
            | Self::FinishOutcome { .. }
            | Self::Expire { .. }
            | Self::NoteSpaceInputsSeen(_) => Some(Ok(())),
            _ => Some(Err(ThreadValidationError::Expired.into())),
        }
    }
}

type Ask = (Command, oneshot::Sender<Result<()>>);
type Commands = mpsc::UnboundedSender<Ask>;

#[derive(Default)]
struct Running {
    all: HashMap<ThreadId, Option<Commands>>,
    is_over: bool,
}

impl Running {
    fn comes(&mut self, thread: ThreadId) -> (Commands, mpsc::UnboundedReceiver<Ask>) {
        let (sender, commands) = mpsc::unbounded_channel();
        self.all.insert(thread, Some(sender.clone()));
        (sender, commands)
    }

    fn all_here(&self) -> impl Iterator<Item = &Commands> {
        self.all.values().flatten()
    }
}

type Threads = Mutex<Running>;

pub type McpResolver = Arc<dyn Fn(ThreadId, StepMcp) -> Option<StepMcp> + Send + Sync>;
pub type ResourceOriginResolver = Arc<
    dyn Fn(ThreadId, &str, &str, &str) -> Option<meh_proto::content::ResourceOrigin> + Send + Sync,
>;

pub type SpacePreparer =
    Arc<dyn Fn(SpaceId) -> std::result::Result<PreparedSpace, String> + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreparedSpace {
    pub inputs_rev: u64,
    pub are_overridden: bool,
}

struct Shared {
    store: BlockingMutex<Store>,
    reader: Option<BlockingMutex<Reader>>,
    slots: Slots,
    idle_close_after: Duration,
    advanced: Mutex<SystemLimits>,
    fixes_itself: AtomicBool,
    name: Mutex<String>,
    catalog: Arc<dyn Catalog>,
    runtime: Arc<dyn Runtime>,
    updates: broadcast::Sender<Update>,
    connector_calls: Mutex<HashMap<(ThreadId, QuestionId), watch::Sender<u64>>>,
    traces: Mutex<HashMap<ThreadId, String>>,
    live_status: Mutex<HashMap<ThreadId, Live>>,
    tool_dones: Mutex<HashMap<ThreadId, u64>>,
    signed_out: Mutex<HashSet<ProfileId>>,
    quotas: Mutex<BTreeMap<ProfileId, Vec<Reading>>>,
    sign_ins: Mutex<HashMap<ProfileId, u64>>,
    agents_off: Mutex<BTreeSet<ProfileId>>,
    were_told_its_off: Mutex<BTreeSet<ProfileId>>,
    starting: Mutex<KeyedLock<ThreadId>>,
    knows_accounts: AtomicBool,
    without_account: Mutex<HashSet<ThreadId>>,
    steps_done: AtomicU64,
    threads: Weak<Threads>,
    has_looked: watch::Sender<bool>,
    letters: Notify,
    files: OnceLock<Files>,
    mcp_resolver: OnceLock<McpResolver>,
    resource_origin_resolver: OnceLock<ResourceOriginResolver>,
    space_preparer: OnceLock<SpacePreparer>,
    repos_stay: RwLock<()>,
    trails: trails::Trails,
    media: Arc<Media>,
}

impl RepoLookup for Shared {
    fn repo_for(&self, thread: ThreadId) -> Result<Repo<'_>> {
        let turn = self.repos_stay.read();
        let stays = turn.unwrap_or_else(PoisonError::into_inner);
        let path = self.store.with(|store| store.local(thread))?.repo;
        Ok(Repo::guarded(path, stays))
    }
}

impl Shared {
    fn agent_is_off(&self, profile: ProfileId) -> bool {
        self.agents_off.lock().unwrap().contains(&profile)
    }

    pub(super) fn record_live(&self, thread: ThreadId, live: &Live) -> Option<Live> {
        let mut statuses = self.live_status.lock().unwrap();
        let mut current = statuses.remove(&thread);
        let applied = live.apply_status(&mut current);
        if let Some(live) = current {
            statuses.insert(thread, live);
        }
        applied
    }

    pub(super) fn clear_live(&self, thread: ThreadId) {
        self.live_status.lock().unwrap().remove(&thread);
    }

    pub(super) fn clear_live_on_event(&self, thread: ThreadId, kind: &EventKind) {
        let mut statuses = self.live_status.lock().unwrap();
        let mut current = statuses.remove(&thread);
        kind.apply_to_live_status(&mut current);
        if let Some(kept) = current {
            statuses.insert(thread, kept);
        }
    }

    fn habitat(self: &Arc<Self>, thread: ThreadId, local: &Local) -> Arc<dyn Habitat> {
        match &local.lives_in {
            HabitatLocation::Host => Arc::new(Host::new(thread, self.clone(), local)),
            HabitatLocation::Folder | HabitatLocation::Space => Arc::new(Folder::new(local)),
            HabitatLocation::Sandbox(instance) => Arc::new(Sandbox {
                thread,
                repos: self.clone(),
                runtime: self.runtime.clone(),
                tree: local.worktree.clone(),
                instance: instance.clone(),
            }),
        }
    }

    async fn brings_commits(self: &Arc<Self>, of: ThreadId, to: ThreadId) -> Result<()> {
        let local = |thread| self.store.with(|store| store.local(thread));
        let apart = |local: &Local| matches!(local.lives_in, HabitatLocation::Sandbox(_));
        let to_its = local(to)?;
        if !apart(&to_its) {
            return Ok(());
        }
        let its = local(of)?;
        if !apart(&its) {
            return Ok(());
        }
        self.habitat(of, &its).sync_to_repo().await?;
        self.habitat(to, &to_its)
            .import_branch(its.worktree.branch)
            .await
    }

    fn look_up<T>(&self, work: impl FnOnce(Reads<'_>) -> T) -> T {
        match &self.reader {
            Some(reader) => reader.with(|reader| work(reader.reads())),
            None => self.store.with(|store| work(store.reads())),
        }
    }

    fn fixes_itself(&self) -> bool {
        self.fixes_itself.load(Ordering::Relaxed)
    }

    fn advanced(&self) -> SystemLimits {
        *self.advanced.lock().unwrap()
    }

    fn tool_done_counted(&self, thread: ThreadId) {
        *self.tool_dones.lock().unwrap().entry(thread).or_default() += 1;
    }
    fn tell(self: &Arc<Self>, told: Option<Told>) {
        match told {
            Some(Told::Here { parent, .. }) => self.look_again(parent),
            Some(Told::Elsewhere) => self.letters.notify_one(),
            None => {}
        }
    }

    fn look_again(self: &Arc<Self>, thread: ThreadId) {
        if let Err(error) = self.order(thread, Command::Ready) {
            tracing::debug!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "couldn't look at a thread again");
        }
    }

    fn order(
        self: &Arc<Self>,
        thread: ThreadId,
        command: Command,
    ) -> Result<oneshot::Receiver<Result<()>>> {
        let threads = self.threads.upgrade().ok_or(WorkerError::Gone)?;
        let mut threads = threads.lock().unwrap();
        let (reply, wait) = oneshot::channel();
        let its = match threads.all.get(&thread).ok_or(StoreError::NoThread)? {
            Some(its) => its.clone(),
            None if threads.is_over => return Err(WorkerError::Gone),
            None => {
                let (its, commands) = threads.comes(thread);
                tokio::spawn(self.clone().comes_back(thread, commands));
                its
            }
        };
        its.send((command, reply)).map_err(|_| WorkerError::Gone)?;
        Ok(wait)
    }

    async fn comes_back(self: Arc<Self>, thread: ThreadId, commands: mpsc::UnboundedReceiver<Ask>) {
        match self.actor(thread) {
            Ok(mut actor) => {
                actor.recover_after_disconnect(CutOff::Meh, None);
                self.run(actor, commands).await;
            }
            Err(error) => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "couldn't get an archived thread");
                self.isnt_here(thread, commands, error);
            }
        }
    }

    fn isnt_here(
        &self,
        thread: ThreadId,
        mut commands: mpsc::UnboundedReceiver<Ask>,
        why: WorkerError,
    ) {
        if let Some(threads) = self.threads.upgrade() {
            threads.lock().unwrap().all.insert(thread, None);
        }
        let mut why = Some(why);
        while let Ok((_, reply)) = commands.try_recv() {
            let _ = reply.send(Err(why.take().unwrap_or(WorkerError::Gone)));
        }
    }

    fn leaves(&self, thread: ThreadId, commands: &mpsc::UnboundedReceiver<Ask>) -> bool {
        let Some(threads) = self.threads.upgrade() else {
            return true;
        };
        let mut threads = threads.lock().unwrap();
        let may_leave = commands.is_empty() && !threads.is_over;
        if may_leave {
            threads.all.insert(thread, None);
        }
        may_leave
    }

    async fn looks_through(self: Arc<Self>, archived: Vec<ThreadId>) {
        for thread in archived {
            match self.order(thread, Command::Ready) {
                Ok(looked) => drop(looked.await),
                Err(WorkerError::Gone) => break,
                Err(_) => {}
            }
        }
        self.has_looked.send_replace(true);
    }

    fn starts(&self, thread: ThreadId) -> Arc<tokio::sync::Mutex<()>> {
        self.starting.lock().unwrap().get(thread)
    }
}

fn turns_here(chosen: Option<u32>) -> u32 {
    let cores = std::thread::available_parallelism().map_or(4, usize::from);
    chosen.unwrap_or_else(|| usual_turns(u32::try_from(cores).unwrap_or(u32::MAX)))
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub turns: u32,
    pub idle_close_after: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            turns: turns_here(None),
            idle_close_after: Duration::from_secs(10 * 60),
        }
    }
}

#[derive(Clone)]
pub struct Worker {
    shared: Arc<Shared>,
    threads: Arc<Threads>,
}

impl Worker {
    pub fn start(
        store: Store,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
    ) -> Result<Self> {
        Self::start_attached(store, catalog, runtime, Attached::default())
    }

    pub fn start_with(
        store: Store,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
        limits: Limits,
    ) -> Result<Self> {
        Self::start_with_attached(store, catalog, runtime, limits, Attached::default())
    }

    pub fn start_attached(
        store: Store,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
        attached: Attached,
    ) -> Result<Self> {
        let most = store.setting(MOST_TURNS)?;
        let limits = Limits {
            turns: turns_here(most),
            ..Limits::default()
        };
        Self::start_with_attached(store, catalog, runtime, limits, attached)
    }

    pub fn start_with_attached(
        store: Store,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
        limits: Limits,
        mut attached: Attached,
    ) -> Result<Self> {
        let (updates, _) = broadcast::channel(1024);
        let threads = store.reads().all()?;
        let advanced = store.advanced()?;
        let agents_off = store.setting(AGENTS_OFF)?;
        let fixes_itself = store.setting(FIXES_ITSELF)?;
        let files = OnceLock::new();
        if let Some(found) = store.files() {
            let _ = files.set(found);
        }
        let running = Arc::<Threads>::default();
        let shared = Arc::new(Shared {
            reader: store.reader()?.map(BlockingMutex::new),
            media: Media::new(store.previews()),
            store: BlockingMutex::new(store),
            slots: Slots::new(limits.turns),
            idle_close_after: limits.idle_close_after,
            advanced: Mutex::new(advanced),
            fixes_itself: AtomicBool::new(fixes_itself),
            name: Mutex::new("this device".to_owned()),
            catalog,
            runtime: runtime.clone(),
            updates,
            connector_calls: Mutex::default(),
            traces: Mutex::default(),
            live_status: Mutex::default(),
            trails: trails::Trails::default(),
            tool_dones: Mutex::default(),
            signed_out: Mutex::default(),
            quotas: Mutex::default(),
            sign_ins: Mutex::default(),
            agents_off: Mutex::new(agents_off),
            were_told_its_off: Mutex::default(),
            starting: Mutex::default(),
            knows_accounts: AtomicBool::default(),
            without_account: Mutex::default(),
            steps_done: AtomicU64::default(),
            threads: Arc::downgrade(&running),
            has_looked: watch::Sender::new(true),
            letters: Notify::new(),
            files,
            mcp_resolver: OnceLock::new(),
            resource_origin_resolver: OnceLock::new(),
            space_preparer: OnceLock::new(),
            repos_stay: RwLock::default(),
        });
        let worker = Self {
            shared,
            threads: running,
        };
        let (mut actors, mut archived) = (vec![], vec![]);
        for (thread, (_, summary)) in threads {
            let is_attached =
                attached.sessions.contains_key(&thread) || attached.scripts.contains_key(&thread);
            if summary.archived.is_some() && !is_attached {
                archived.push(thread);
                continue;
            }
            let mut actor = worker.shared.actor(thread)?;
            let mut handled = false;
            let mut rejected = false;
            if let Some(session) = attached.sessions.remove(&thread) {
                let already_ended =
                    session.ended && actor.is_already_ended(&session.run_id, session.last_seq);
                if already_ended {
                    runtime.ack(&session.run_id, session.last_seq);
                } else if actor.attach_session(session) {
                    handled = true;
                } else {
                    rejected = true;
                }
            }
            if let Some(script) = attached.scripts.remove(&thread) {
                if !handled && script.kind == ScriptKind::Setup && actor.has_setup() {
                    actor.attach_setup_script(script);
                    handled = true;
                } else if script.kind == ScriptKind::Cleanup && actor.can_attach_cleanup() {
                    actor.attach_cleanup_script(script);
                } else {
                    runtime.ack_script(&script.script_id);
                }
            }
            if rejected || !handled {
                actor.recover_after_disconnect(CutOff::Meh, None);
            }
            actors.push((thread, actor));
        }
        for (thread, session) in attached.sessions {
            let runtime = runtime.clone();
            let live = session.session;
            tokio::spawn(async move {
                let _ = live.close(CloseWhen::Always).await;
                let _ = runtime.stop_processes(&[thread], None).await;
            });
        }
        for (_, script) in attached.scripts {
            runtime.ack_script(&script.script_id);
        }
        let mut threads = worker.threads.lock().unwrap();
        threads.all = archived.iter().map(|thread| (*thread, None)).collect();
        for (thread, actor) in actors {
            tokio::spawn(worker.shared.clone().run(actor, threads.comes(thread).1));
        }
        drop(threads);
        if !archived.is_empty() {
            worker.shared.has_looked.send_replace(false);
            tokio::spawn(worker.shared.clone().looks_through(archived));
        }
        Ok(worker)
    }

    pub fn keep_files_in(&self, files: Files) {
        let _ = self.shared.files.set(files);
    }

    pub fn resolve_mcp_with(&self, resolver: McpResolver) {
        let _ = self.shared.mcp_resolver.set(resolver);
    }

    pub fn resolve_resource_origin_with(&self, resolver: ResourceOriginResolver) {
        let _ = self.shared.resource_origin_resolver.set(resolver);
    }

    pub fn prepare_spaces_with(&self, preparer: SpacePreparer) {
        let _ = self.shared.space_preparer.set(preparer);
    }

    pub fn set_name(&self, name: String) {
        *self.shared.name.lock().unwrap() = name;
    }

    pub fn most_turns(&self) -> u32 {
        self.shared.slots.most()
    }

    pub fn set_most_turns(&self, most: Option<u32>) -> Result<()> {
        if self.setting::<Option<u32>>(MOST_TURNS)? != most {
            self.set_setting(MOST_TURNS, &most)?;
        }
        self.shared.slots.set_most(turns_here(most));
        Ok(())
    }

    pub fn advanced(&self) -> SystemLimits {
        self.shared.advanced()
    }

    pub fn set_fixes_itself(&self, fixes_itself: bool) -> Result<()> {
        let before = &self.shared.fixes_itself;
        if before.swap(fixes_itself, Ordering::Relaxed) != fixes_itself {
            self.set_setting(FIXES_ITSELF, &fixes_itself)?;
        }
        Ok(())
    }

    pub fn set_advanced(&self, advanced: SystemLimits) -> Result<()> {
        if self.advanced() != advanced {
            self.shared
                .store
                .with(|store| store.set_advanced(&advanced))?;
            *self.shared.advanced.lock().unwrap() = advanced;
        }
        Ok(())
    }

    pub fn hold_turns(&self) -> bool {
        if !self.shared.slots.close() {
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

    pub fn room(&self) -> watch::Receiver<Room> {
        self.shared.slots.room()
    }

    pub fn let_turns(&self) {
        self.shared.slots.open();
    }

    pub fn is_broken(&self) -> bool {
        self.shared.store.is_poisoned()
            || self
                .shared
                .reader
                .as_ref()
                .is_some_and(BlockingMutex::is_poisoned)
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        self.threads.lock().unwrap().all.keys().copied().collect()
    }

    fn running(&self) -> Vec<Commands> {
        self.threads.lock().unwrap().all_here().cloned().collect()
    }

    fn ends(&self) -> Vec<Commands> {
        self.shared.slots.let_nobody_else_start();
        let mut threads = self.threads.lock().unwrap();
        threads.is_over = true;
        threads.all_here().cloned().collect()
    }

    async fn end_all(&self, command: fn() -> Command) {
        let mut ending = vec![];
        for thread in self.ends() {
            let (reply, wait) = oneshot::channel();
            let _ = thread.send((command(), reply));
            ending.push(wait);
        }
        for wait in ending {
            let _ = wait.await;
        }
    }

    pub async fn stop(&self) {
        self.end_all(|| Command::Quit).await;
    }

    pub async fn detach(&self) {
        self.end_all(|| Command::Detach).await;
    }

    pub async fn wait_saved(&self, thread: ThreadId, run_id: RunId, seq: u64) {
        if seq == 0 {
            return;
        }
        let _ = self.ask(thread, Command::WaitSaved { run_id, seq }).await;
    }

    #[cfg(test)]
    pub(crate) async fn close_agent_for_handoff(&self, thread: ThreadId) -> actor::AgentGone {
        let (done, result) = oneshot::channel();
        let sent = self
            .ask(thread, Command::CloseAgentForHandoff { done })
            .await;
        match sent {
            Ok(()) => result
                .await
                .unwrap_or_else(|_| actor::AgentGone::NotCertain("the thread is gone".to_owned())),
            Err(error) => actor::AgentGone::NotCertain(error.to_string()),
        }
    }

    #[cfg(test)]
    pub(crate) async fn hand_off(
        &self,
        thread: ThreadId,
        account: ProfileId,
        choice: ModelChoice,
        note: Option<String>,
    ) -> std::result::Result<(), String> {
        let catalog = self.shared.catalog.clone();
        let known = catalog
            .has_model(account, &choice)
            .await
            .map_err(|why| format!("couldn't check that account's model: {why}"))?;
        if !known {
            return Err("that account doesn't have that model".to_owned());
        }
        let (done, result) = oneshot::channel();
        let sent = self
            .ask(
                thread,
                Command::HandOff {
                    account,
                    choice,
                    note,
                    done,
                },
            )
            .await;
        match sent {
            Ok(()) => result
                .await
                .unwrap_or_else(|_| Err("the thread is gone".to_owned())),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn tool_call_answer(
        &self,
        thread: ThreadId,
        id: &str,
    ) -> Result<Option<serde_json::Value>> {
        Ok(self
            .shared
            .store
            .with(|store| store.tool_call_answer(thread, id))?)
    }

    pub async fn save_tool_call(&self, thread: ThreadId, tool_call: SavedToolCall) -> Result<()> {
        self.ask(thread, Command::SaveToolCall(tool_call)).await
    }

    pub async fn note_space_inputs_seen(&self, thread: ThreadId, rev: u64) -> Result<()> {
        self.ask(thread, Command::NoteSpaceInputsSeen(rev)).await
    }

    pub fn delete_tool_call(&self, thread: ThreadId, id: &str) -> Result<()> {
        Ok(self
            .shared
            .store
            .with(|store| store.delete_tool_call(thread, id))?)
    }

    pub async fn settled(&self) {
        let steps_done = || self.shared.steps_done.load(Ordering::SeqCst);
        let mut has_looked = self.shared.has_looked.subscribe();
        let _ = has_looked.wait_for(|has_looked| *has_looked).await;
        loop {
            let before = steps_done();
            let mut are_settled = true;
            for thread in self.running() {
                let (reply, settles) = oneshot::channel();
                let is_gone = thread.send((Command::Settle, reply)).is_err();
                are_settled &= is_gone || settles.await.is_ok();
            }
            if are_settled && steps_done() == before {
                return;
            }
        }
    }

    pub fn traceparent(&self, thread: ThreadId) -> Option<String> {
        self.shared.traces.lock().unwrap().get(&thread).cloned()
    }

    pub fn tool_done_count(&self, thread: ThreadId) -> u64 {
        self.shared
            .tool_dones
            .lock()
            .unwrap()
            .get(&thread)
            .copied()
            .unwrap_or_default()
    }

    pub fn quotas_of(
        &self,
        is_there: impl Fn(&ProfileId) -> bool,
    ) -> BTreeMap<ProfileId, Vec<Reading>> {
        let mut quotas = self.shared.quotas.lock().unwrap();
        quotas.retain(|profile, _| is_there(profile));
        quotas.clone()
    }

    pub fn updates(&self) -> broadcast::Receiver<Update> {
        self.shared.updates.subscribe()
    }

    pub fn after(&self, thread: ThreadId, after: u64, limit: usize) -> Result<Vec<Event>> {
        Ok(self
            .shared
            .look_up(|reads| reads.after(thread, after, limit))?)
    }

    pub fn user_message_events(&self, thread: ThreadId) -> Result<Vec<Event>> {
        Ok(self
            .shared
            .look_up(|reads| reads.user_message_events(thread))?)
    }

    pub fn opened_after(&self, thread: ThreadId, after: u64, limit: usize) -> Result<Vec<Event>> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.opened_after(thread, after, limit))?)
    }

    pub fn turn_page(
        &self,
        thread: ThreadId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<TurnPage> {
        Ok(self
            .shared
            .look_up(|reads| reads.turn_page(thread, before, limit))?)
    }

    pub fn widget_steps(
        &self,
        thread: ThreadId,
        first: u64,
        last: u64,
        tools: &BTreeMap<String, Vec<String>>,
        limit: usize,
    ) -> Result<meh_link::api::gateway_rpc::WidgetStepsReply> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.widget_steps(thread, first, last, tools, limit))?)
    }

    pub fn turn(&self, thread: ThreadId, at: u64) -> Result<Option<Turn>> {
        Ok(self.shared.look_up(|reads| reads.turn(thread, at))?)
    }

    pub fn summary(&self, thread: ThreadId) -> Result<Summary> {
        let summary = self.shared.store.with(|store| store.summary(thread))?;
        Ok(summary.ok_or(StoreError::NoThread)?)
    }

    pub fn all(&self) -> Result<BTreeMap<ThreadId, (ThreadTarget, Summary)>> {
        Ok(self.shared.look_up(|reads| reads.all())?)
    }

    pub fn running_threads(&self) -> Vec<(ThreadId, String)> {
        let all = log_error("couldn't look for running threads", self.all());
        let all = all.unwrap_or_default();
        all.into_iter()
            .filter(|(_, (_, summary))| summary.blocks_move())
            .map(|(thread, (_, summary))| (thread, summary.title))
            .collect()
    }

    pub fn look_up<T>(
        &self,
        work: impl FnOnce(Reads<'_>) -> std::result::Result<T, StoreError>,
    ) -> Result<T> {
        Ok(self.shared.look_up(work)?)
    }

    pub fn keep(&self, thread: ThreadId, at_ms: u64) -> Result<()> {
        Ok(self.shared.store.with(|store| store.keep(thread, at_ms))?)
    }

    pub fn projects(&self) -> Result<BTreeSet<ProjectId>> {
        Ok(self.shared.look_up(|reads| reads.projects())?)
    }

    pub fn move_threads(&self, from: ProjectId, to: ThreadTarget) -> Result<()> {
        Ok(self
            .shared
            .store
            .with(|store| store.move_threads(from, to))?)
    }

    pub fn repo_moves(
        &self,
        from: &Path,
        to: &Path,
        moves: impl FnOnce() -> std::result::Result<(), GitError>,
    ) -> Result<()> {
        let shared = &self.shared;
        let turn = shared.repos_stay.write();
        let _nobody_uses_it = turn.unwrap_or_else(PoisonError::into_inner);
        moves()?;
        Ok(shared.store.with(|store| store.repo_moved(from, to))?)
    }

    pub fn worktrees_of(&self, repo: &Path) -> Result<Vec<Worktree>> {
        Ok(self.shared.look_up(|reads| reads.worktrees_of(repo))?)
    }

    pub fn target(&self, thread: ThreadId) -> Result<ThreadTarget> {
        Ok(self.shared.store.with(|store| store.target(thread))?)
    }

    pub fn project(&self, thread: ThreadId) -> Result<ProjectId> {
        self.target(thread)?
            .as_project_or(WorkerError::NotInAProject)
    }

    pub fn is_chat(&self, thread: ThreadId) -> bool {
        self.local(thread).is_ok_and(|local| local.is_chat)
    }

    pub fn is_plain_folder(&self, thread: ThreadId) -> bool {
        self.local(thread)
            .is_ok_and(|local| local.lives_in.is_plain_folder())
    }

    pub fn is_space(&self, thread: ThreadId) -> bool {
        self.local(thread)
            .is_ok_and(|local| local.lives_in == HabitatLocation::Space)
    }

    pub async fn brings_commits(&self, of: ThreadId, to: ThreadId) -> Result<()> {
        self.shared.brings_commits(of, to).await
    }

    pub fn is_sandboxed(&self, thread: ThreadId) -> Result<bool> {
        let lives_in = self.local(thread)?.lives_in;
        Ok(matches!(lives_in, HabitatLocation::Sandbox(_)))
    }

    pub fn can_reach(&self, from: ThreadId, to: ThreadId) -> bool {
        match self.is_sandboxed(from) {
            Ok(false) => true,
            Ok(true) => self.is_sandboxed(to).unwrap_or(false),
            Err(_) => false,
        }
    }

    pub fn local(&self, thread: ThreadId) -> Result<Local> {
        Ok(self.shared.store.with(|store| store.local(thread))?)
    }

    pub fn is_unattended(&self, thread: ThreadId) -> bool {
        self.local(thread)
            .is_ok_and(|local| local.is_unattended_now())
    }

    pub fn habitat(&self, thread: ThreadId) -> Result<Arc<dyn Habitat>> {
        Ok(self.habitat_of(thread, &self.local(thread)?))
    }

    pub fn habitat_of(&self, thread: ThreadId, local: &Local) -> Arc<dyn Habitat> {
        self.shared.habitat(thread, local)
    }

    pub fn search(&self, search: &SearchThreads) -> Result<Vec<Hit>> {
        self.search_in(search, None)
    }

    pub fn search_in(
        &self,
        search: &SearchThreads,
        targets: Option<&[ThreadTarget]>,
    ) -> Result<Vec<Hit>> {
        Ok(self
            .shared
            .look_up(|reads| reads.search_in(search, targets))?)
    }

    pub fn find_in_thread(
        &self,
        thread: ThreadId,
        words: &str,
        after: u64,
    ) -> Result<FoundInThread> {
        const AT_ONCE: usize = 500;
        let mut before = None;
        let batches = std::iter::from_fn(|| {
            let batch = self.look_up(|reads| reads.logged_before(thread, after, before, AT_ONCE));
            match batch {
                Ok(batch) => {
                    before = Some(batch.last()?.seq);
                    Some(Ok(batch))
                }
                Err(error) => Some(Err(error)),
            }
        });
        let read = |logged: Logged| {
            let whole = || {
                let store = &self.shared.store;
                store.with(|store| store.read_whole(thread, &logged))
            };
            logged.read().or_else(whole)
        };
        let events = batches.flat_map(|batch| {
            let (events, error) = match batch {
                Ok(batch) => (batch, None),
                Err(error) => (vec![], Some(Err(error))),
            };
            events.into_iter().filter_map(read).map(Ok).chain(error)
        });
        FoundInThread::among(words, events)
    }

    pub fn last_message(&self, thread: ThreadId) -> Result<Option<String>> {
        Ok(self.shared.store.with(|store| store.last_message(thread))?)
    }

    pub fn turns(&self, thread: ThreadId) -> Result<Vec<(u64, Usage)>> {
        Ok(self.shared.look_up(|reads| reads.turns(thread))?)
    }

    pub fn last_turn_ended_at(&self, thread: ThreadId) -> Result<u64> {
        Ok(self
            .shared
            .look_up(|reads| reads.last_turn_ended_at(thread))?)
    }

    pub fn ledger(&self) -> Result<String> {
        Ok(self.shared.look_up(|reads| reads.ledger())?)
    }

    pub fn next_turn_began_ms(&self, thread: ThreadId, after: u64) -> Result<Option<u64>> {
        Ok(self
            .shared
            .look_up(|reads| reads.next_turn_began_ms(thread, after))?)
    }

    pub fn commits_counted(&self, thread: ThreadId) -> Result<CommitStatsCursor> {
        Ok(self.shared.look_up(|reads| reads.commits_counted(thread))?)
    }

    pub fn commits_uncounted(&self, only: Option<ThreadId>) -> Result<Vec<TurnUsed>> {
        Ok(self
            .shared
            .look_up(|reads| reads.commits_uncounted(only, now_ms()))?)
    }

    pub fn made(
        &self,
        thread: ThreadId,
        seq: u64,
        its: &CommitStatsResult,
        until_ms: u64,
    ) -> Result<()> {
        if self
            .shared
            .store
            .with(|store| store.made(thread, seq, its, until_ms))?
        {
            let _ = self.shared.updates.send(Update::CommitsCounted);
        }
        Ok(())
    }

    pub fn used_after(&self, number: u64, limit: usize) -> Result<Vec<TurnUsed>> {
        Ok(self
            .shared
            .look_up(|reads| reads.used_after(number, limit))?)
    }

    pub fn media(&self) -> &Arc<Media> {
        &self.shared.media
    }

    pub async fn version(&self, thread: ThreadId, blob: BlobId, version: Version) -> Result<Found> {
        let store = &self.shared.store;
        if !store.with(|store| store.has_blob(blob, thread))? {
            return Ok(Found::Gone);
        }
        let shared = self.shared.clone();
        let read = move || shared.store.with(|store| store.blob(blob, thread));
        let media = &self.shared.media;
        Ok(media.version(thread, blob, version, read).await?)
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

    pub fn connector_names(&self, thread: ThreadId) -> Result<Names> {
        let names = |store: &mut Store| store.connector_names(thread);
        Ok(self.shared.store.with(names)?)
    }

    pub fn server_names(&self, thread: ThreadId) -> Result<ServerNames> {
        let names = |store: &mut Store| store.server_names(thread);
        Ok(self.shared.store.with(names)?)
    }

    pub fn add_server_names(&self, thread: ThreadId, names: &ServerNames) -> Result<ServerNames> {
        let add = |store: &mut Store| store.add_server_names(thread, names);
        Ok(self.shared.store.with(add)?)
    }

    pub fn add_connector_names(&self, thread: ThreadId, names: &Names) -> Result<()> {
        let add = |store: &mut Store| store.add_connector_names(thread, names);
        Ok(self.shared.store.with(add)?)
    }

    pub async fn create(&self, new: NewThread) -> Result<ThreadId> {
        let only = self.only_start(new.id).await;
        self.create_alone(new, &only).await
    }

    pub async fn only_start(&self, thread: ThreadId) -> OnlyStart {
        OnlyStart(self.shared.starts(thread).lock_owned().await)
    }

    pub fn has_begun(&self, thread: ThreadId) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| Ok::<_, StoreError>(store.summary(thread)?.is_some()))?)
    }

    pub async fn create_alone(&self, new: NewThread, only: &OnlyStart) -> Result<ThreadId> {
        self.create_alone_with_reply(new, only, None).await
    }

    pub async fn create_alone_with_reply(
        &self,
        new: NewThread,
        _: &OnlyStart,
        reply_to: Option<meh_proto::event::ReplyTo>,
    ) -> Result<ThreadId> {
        validate_initial_message(&new.content, new.device.is_some())?;
        let thread = new.id;
        if self.summary(thread).is_ok() {
            return Ok(thread);
        }
        let store = &self.shared.store;
        if store.with(|store| store.was_deleted(thread))? {
            return Err(WorkerError::Deleted);
        }
        let titled = new.title.as_deref().and_then(excerpt::given).is_some();
        let title = excerpt::title(new.title.as_deref(), &new.content);
        let is_chat = new.is_chat;
        let (tree, lives_in, gets_files) = if let Some(lives_in) = new.opens {
            let repo = new.repo.clone();
            let open = move || habitat::open_folder(&repo);
            let tree = meh_telemetry::blocking(open).await??;
            (tree, lives_in, false)
        } else {
            let spec = NewWorktree {
                repo: new.repo.clone(),
                root: new.root,
                title: title.clone(),
                from: new.from,
            };
            let sandbox = new.sandbox;
            let make = move || {
                let (tree, lives_in) = habitat::create(&spec, sandbox)?;
                let gets_files =
                    !is_chat && repository::has_worktree_includes(&spec.repo, &tree.base);
                Ok::<_, WorkerError>((tree, lives_in, gets_files))
            };
            meh_telemetry::blocking(make).await??
        };

        let (profile, choice, parent) = (new.profile, new.choice, new.parent);
        let kind = EventKind::Created {
            title,
            profile,
            choice,
            parent,
            is_sandboxed: matches!(lives_in, HabitatLocation::Sandbox(_)),
        };
        let setup = Some(new.setup).filter(|setup| gets_files || *setup != Setup::default());
        let unattended = new.automation.is_some_and(|its| its.unattended);
        let local = Local {
            repo: new.repo,
            is_chat: new.is_chat,
            worktree: tree,
            lives_in,
            setup,
            titled,
            agents_may_rename: !titled || new.sender.is_some(),
            automation: new.automation,
            unattended,
            turn_unattended: false,
            ..Local::default()
        };
        let mut content = new.content;
        self.shared.media.describe(&mut content).await;
        let is_person =
            meh_proto::event::Author::of(new.device, new.sender.as_ref(), new.artifact.as_ref())
                .is_a_person();
        let reply_to = is_person
            .then_some(new.device)
            .flatten()
            .and_then(|_| actor::replies::resolve_initial_space_reply(reply_to, &content));
        let said = EventKind::UserMessage {
            id: new.message.unwrap_or_else(|| MessageId::made_at(now_ms())),
            content,
            device: is_person.then_some(new.device).flatten(),
            queued: false,
            from: new
                .sender
                .filter(|_| is_person || new.artifact.is_none())
                .filter(|_| new.device.is_none()),
            artifact: new.artifact.map(Box::new),
            reply_to,
        };
        let first = [kind].into_iter().chain(noted(new.notes));
        let first = first.chain(new.not_fetched.map(didnt_fetch)).chain([said]);
        let (target, first) = (new.target, first.collect());
        let written = store.with(|store| store.create(thread, target, now_ms(), first, &local))?;
        for event in written.events {
            self.shared.media.were_saved(thread, &event.kind);
            let summary = Box::new(written.summary.clone());
            let _ = self.shared.updates.send(Update::Event {
                thread,
                target,
                event,
                summary,
            });
        }
        let actor = self.shared.actor(thread)?;
        let actor = actor.asked_by(meh_telemetry::here());
        let mut threads = self.threads.lock().unwrap();
        if threads.is_over {
            threads.all.insert(thread, None);
        } else {
            tokio::spawn(self.shared.clone().run(actor, threads.comes(thread).1));
        }
        drop(threads);
        Ok(thread)
    }

    pub async fn send(
        &self,
        thread: ThreadId,
        content: Vec<Block>,
        device: Option<DeviceId>,
    ) -> Result<()> {
        self.hear(thread, Said::new(content, device)).await
    }

    pub fn knows(&self, thread: ThreadId, message: Option<MessageId>) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.knows(thread, message))?)
    }

    pub fn has_link(&self, thread: ThreadId, uri: &str) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.has_link(thread, uri))?)
    }

    pub fn names(&self, thread: ThreadId, paths: &[String]) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.names(thread, paths))?)
    }

    pub async fn hear(&self, thread: ThreadId, said: Said) -> Result<()> {
        let Said {
            id,
            mut content,
            device,
            from,
            artifact,
            seen,
            settles_new_task,
            reply_to,
        } = said;
        self.shared.media.describe(&mut content).await;
        let is_person =
            meh_proto::event::Author::of(device, from.as_ref(), artifact.as_ref()).is_a_person();
        let command = Command::Send {
            id,
            content,
            device: is_person.then_some(device).flatten(),
            from: from.filter(|_| device.is_none() && artifact.is_none()),
            artifact,
            seen,
            settles_new_task,
            reply_to: reply_to.filter(|_| is_person),
            traceparent: meh_telemetry::here(),
        };
        self.ask(thread, command).await
    }

    pub async fn edit(
        &self,
        thread: ThreadId,
        message: MessageId,
        content: Vec<Block>,
        edit: Option<EditId>,
    ) -> Result<()> {
        let command = Command::Edit {
            message,
            content,
            edit,
        };
        self.ask(thread, command).await
    }

    pub async fn remove(&self, thread: ThreadId, message: MessageId) -> Result<()> {
        self.ask(thread, Command::Remove(message)).await
    }

    pub fn holds_a_message(&self, thread: ThreadId) -> Result<bool> {
        Ok(self.shared.store.with(|store| store.holds_any(thread))?)
    }

    pub async fn begin_edit(
        &self,
        thread: ThreadId,
        message: MessageId,
        edit: EditId,
    ) -> Result<()> {
        self.ask(thread, Command::BeginEdit { message, edit }).await
    }

    pub async fn leave_edit(
        &self,
        thread: ThreadId,
        message: MessageId,
        edit: EditId,
    ) -> Result<()> {
        self.ask(thread, Command::LeaveEdit { message, edit }).await
    }

    pub async fn send_paused(&self, thread: ThreadId, message: MessageId) -> Result<()> {
        self.ask(thread, Command::SendPaused(message)).await
    }

    pub async fn move_before(
        &self,
        thread: ThreadId,
        message: MessageId,
        before: Option<MessageId>,
    ) -> Result<()> {
        self.ask(thread, Command::Move { message, before }).await
    }

    pub async fn tool_done(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::ToolDone).await
    }

    pub async fn stop_turn(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Stop(WaitsForYou::YouStoppedIt))
            .await
    }

    pub async fn stop_turn_for_a_thread(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Stop(WaitsForYou::AThreadStoppedIt))
            .await
    }

    pub async fn interrupt(
        &self,
        thread: ThreadId,
        messages: Vec<MessageId>,
        keeps_what_runs: bool,
    ) -> Result<()> {
        let interrupt = Command::Interrupt {
            messages,
            keeps_what_runs,
        };
        self.ask(thread, interrupt).await
    }

    pub async fn answer(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        device: DeviceId,
        splits_off: Option<EventKind>,
    ) -> Result<()> {
        self.ask(
            thread,
            Command::Answer {
                question,
                answer,
                device,
                from: None,
                splits_off,
            },
        )
        .await
    }

    pub async fn dismiss_question(&self, thread: ThreadId, question: QuestionId) -> Result<()> {
        self.ask(thread, Command::DismissQuestion(question)).await
    }

    pub async fn give_secret(
        &self,
        thread: ThreadId,
        request: SecretRequestId,
        value: Option<Hidden>,
        device: DeviceId,
    ) -> Result<()> {
        self.ask(
            thread,
            Command::GiveSecret {
                request,
                value,
                device,
            },
        )
        .await
    }

    pub async fn answer_as_thread(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        device: DeviceId,
        from: Sender,
    ) -> Result<()> {
        self.ask(
            thread,
            Command::Answer {
                question,
                answer,
                device,
                from: Some(from),
                splits_off: None,
            },
        )
        .await
    }

    pub fn asks(&self, thread: ThreadId) -> Result<Option<Asks>> {
        Ok(self.shared.store.with(|store| store.asks(thread))?)
    }

    pub async fn choose(&self, thread: ThreadId, choice: ModelChoice) -> Result<()> {
        self.ask(thread, Command::Choose(choice)).await
    }

    pub async fn rename(&self, thread: ThreadId, title: String) -> Result<()> {
        self.ask(thread, Command::Rename(title)).await
    }

    pub async fn rename_as_thread(&self, thread: ThreadId, title: String) -> Result<()> {
        self.ask(thread, Command::RenameAsThread(title)).await
    }

    pub async fn suggest_title(&self, thread: ThreadId, title: String) -> Result<()> {
        self.ask(thread, Command::Suggest(title)).await
    }

    pub fn how_it_ended(
        &self,
        thread: ThreadId,
        id: impl std::fmt::Display,
    ) -> Result<Option<EventKind>> {
        let (store, id) = (&self.shared.store, id.to_string());
        Ok(store.with(|store| store.how_it_ended(thread, &id))?)
    }

    pub fn pull_requests(&self, thread: ThreadId) -> Result<Vec<ItsPullRequest>> {
        Ok(self
            .shared
            .store
            .with(|store| store.pull_requests(thread))?)
    }

    pub(crate) async fn outdated(&self, thread: ThreadId, pr: &PrDetail) -> Result<Option<String>> {
        outdated(self.local(thread)?.repo, pr).await
    }

    pub async fn know(&self, thread: ThreadId, fact: ExternalUpdate) -> Result<()> {
        self.ask(thread, Command::Know(fact)).await
    }

    pub async fn take_events(&self, thread: ThreadId, arrived: ArrivedEvents) -> Result<()> {
        self.ask(thread, Command::TakeEvents(arrived)).await
    }

    pub fn put_news(&self, finished: Finished, work: Option<String>) -> Result<()> {
        let (parent, store) = (finished.parent, &self.shared.store);
        if store.with(|store| store.put_news(finished, work))? {
            self.shared.look_again(parent);
        }
        Ok(())
    }

    pub fn would_end_a_wait(&self, thread: ThreadId, others: &Others) -> Result<bool> {
        let items = self.shared.store.with(|store| store.waiting(thread))?;
        let unheard: Vec<_> = items.iter().filter_map(Item::unheard).collect();
        let waits = self.summary(thread)?.waits;
        Ok(would_end(thread, &waits, others, &unheard))
    }

    pub fn has_news(&self, finished: &Finished) -> Result<bool> {
        Ok(self.shared.store.with(|store| store.has_news(finished))?)
    }

    pub fn live_status(&self, thread: ThreadId) -> Option<Live> {
        self.shared
            .live_status
            .lock()
            .unwrap()
            .get(&thread)
            .cloned()
    }

    #[cfg(test)]
    pub(crate) fn set_live_status(&self, thread: ThreadId, live: &Live) {
        self.shared.record_live(thread, live);
    }

    pub fn has_news_on_its_way(&self, parent: ThreadId, child: ThreadId) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.has_news_on_its_way(parent, child))?)
    }

    pub fn letters(&self) -> Result<Letters> {
        Ok(self.shared.store.with(|store| store.letters())?)
    }

    pub fn letter_arrived(&self, letter: &Letter) -> Result<()> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.letter_arrived(letter.n))?)
    }

    pub fn try_letter_again(&self, letter: &Letter, at_ms: u64) -> Result<()> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.try_letter_again(letter.n, at_ms))?)
    }

    pub fn try_letters_now(&self) -> Result<()> {
        self.shared.store.with(|store| store.try_letters_now())?;
        self.shared.letters.notify_one();
        Ok(())
    }

    pub async fn more_letters(&self) {
        self.shared.letters.notified().await;
    }

    pub async fn wait(&self, thread: ThreadId, wait: Wait) -> Result<()> {
        self.wait_tool(thread, vec![wait], None).await
    }

    pub async fn wait_tool(
        &self,
        thread: ThreadId,
        waits: Vec<Wait>,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        self.ask(thread, Command::Wait { waits, tool_call }).await
    }

    pub async fn cancel_wait(&self, thread: ThreadId, wait: WaitId) -> Result<()> {
        self.ask(thread, Command::CancelWait(wait)).await
    }

    pub async fn change_goal(&self, thread: ThreadId, asked: ThreadCommand) -> Result<()> {
        self.ask(thread, Command::ChangeGoal(asked)).await
    }

    pub async fn update_goal(
        &self,
        thread: ThreadId,
        name: String,
        end: Option<GoalEnd>,
        note: String,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        let update = Command::UpdateGoal {
            name,
            end,
            note,
            tool_call,
        };
        self.ask(thread, update).await
    }

    pub async fn stop_task(&self, thread: ThreadId, task: String) -> Result<()> {
        self.ask(thread, Command::StopTask(task)).await
    }

    pub async fn renew_agent(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Renew).await
    }

    pub async fn asked_permission(&self, thread: ThreadId, asked: AskedPermission) -> Result<()> {
        self.ask(thread, Command::AskedPermission(asked)).await
    }

    pub async fn save_outcome(&self, thread: ThreadId, outcome: SavedOutcome) -> Result<()> {
        self.ask(thread, Command::SaveOutcome(outcome)).await
    }

    pub async fn finish_outcome(
        &self,
        thread: ThreadId,
        permission: PermissionId,
        not_ready: Vec<String>,
    ) -> Result<()> {
        let command = Command::FinishOutcome {
            permission,
            not_ready,
        };
        self.ask(thread, command).await
    }

    pub async fn dont_resume(&self, thread: ThreadId, until_ms: Option<u64>) -> Result<()> {
        self.ask(thread, Command::DontResume(until_ms)).await
    }

    pub async fn set_parent(&self, thread: ThreadId, parent: Option<Sender>) -> Result<()> {
        self.ask(thread, Command::SetParent(parent)).await
    }

    pub fn signed_in(&self, profiles: BTreeSet<ProfileId>) {
        let mut out = self.shared.signed_out.lock().unwrap();
        out.retain(|profile| !profiles.contains(profile));
        drop(out);
        let mut sign_ins = self.shared.sign_ins.lock().unwrap();
        for profile in &profiles {
            *sign_ins.entry(*profile).or_default() += 1;
        }
        drop(sign_ins);
        self.accounts_came();
        let all = self.all().unwrap_or_default().into_iter();
        let its = all.filter(|(_, (_, summary))| profiles.contains(&summary.profile));
        self.tell(its.map(|(thread, _)| thread), || Command::Ready);
    }

    pub fn profiles_in_use(&self) -> BTreeSet<ProfileId> {
        let all = self.all().unwrap_or_default().into_values();
        all.map(|(_, summary)| summary.profile).collect()
    }

    pub fn agent_is_off(&self, profile: ProfileId) -> bool {
        self.shared.agent_is_off(profile)
    }

    pub fn agents_are_off(&self, profiles: BTreeSet<ProfileId>) {
        let before = {
            let mut off = self.shared.agents_off.lock().unwrap();
            std::mem::replace(&mut *off, profiles.clone())
        };
        if profiles != before {
            let saved = self.set_setting(AGENTS_OFF, &profiles);
            log_error("couldn't save which agents are off", saved);
        }
        let told = {
            let mut told = self.shared.were_told_its_off.lock().unwrap();
            std::mem::replace(&mut *told, profiles.clone())
        };
        if profiles.is_empty() {
            return;
        }
        let has_to_stop = |summary: &Summary| {
            let is_new = !told.contains(&summary.profile);
            profiles.contains(&summary.profile) && (is_new || summary.now().is_in_a_turn())
        };
        let all = self.all().unwrap_or_default().into_iter();
        let its = all.filter(|(_, (_, summary))| has_to_stop(summary));
        let its = its.map(|(thread, _)| thread);
        self.tell(its, || Command::Stop(WaitsForYou::AgentOff));
    }

    pub fn knows_accounts(&self) {
        self.shared.knows_accounts.store(true, Ordering::SeqCst);
        self.accounts_came();
    }

    #[cfg(test)]
    pub fn has_heard_of_accounts(&self) -> bool {
        self.shared.knows_accounts.load(Ordering::SeqCst)
    }

    fn accounts_came(&self) {
        let waiting = std::mem::take(&mut *self.shared.without_account.lock().unwrap());
        self.tell(waiting, || Command::Ready);
    }

    fn tell(&self, its: impl IntoIterator<Item = ThreadId>, command: impl Fn() -> Command) {
        let threads = self.threads.lock().unwrap();
        for thread in its
            .into_iter()
            .filter_map(|its| threads.all.get(&its)?.as_ref())
        {
            let _ = thread.send((command(), oneshot::channel().0));
        }
    }

    pub async fn ask_user(
        &self,
        thread: ThreadId,
        question: String,
        choices: Vec<String>,
        pick: Option<usize>,
    ) -> Result<()> {
        self.ask_user_tool(thread, question, choices, pick, None)
            .await
    }

    pub async fn ask_secret(
        &self,
        thread: ThreadId,
        name: String,
        why: String,
        minutes: u32,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        if !SecretRequest::is_a_name(&name) {
            return Err(WorkerError::NoName);
        }
        if !(1..=SecretRequest::MOST_MINUTES).contains(&minutes) {
            return Err(WorkerError::NoTime);
        }
        let ask = Command::AskSecret {
            name,
            why,
            minutes,
            tool_call,
        };
        self.ask(thread, ask).await
    }

    pub async fn ask_user_tool(
        &self,
        thread: ThreadId,
        question: String,
        choices: Vec<String>,
        pick: Option<usize>,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        let ask = Command::Ask {
            question,
            choices,
            pick,
            offer: None,
            tool_call,
        };
        self.ask(thread, ask).await
    }

    pub async fn record(&self, thread: ThreadId, kind: EventKind) -> Result<()> {
        self.record_tool(thread, kind, None).await
    }

    pub async fn record_tool(
        &self,
        thread: ThreadId,
        kind: EventKind,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        self.record_tool_and_wait(thread, kind, None, tool_call)
            .await
    }

    pub async fn record_tool_and_wait(
        &self,
        thread: ThreadId,
        mut kind: EventKind,
        auto_wait: Option<Wait>,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        self.shared.media.describe(kind.content_mut()).await;
        self.ask(
            thread,
            Command::Record {
                kind,
                auto_wait,
                tool_call,
            },
        )
        .await
    }

    pub async fn forget_notes(&self, is_gone: impl Fn(&str) -> bool) -> Result<()> {
        for (thread, (_, summary)) in self.all()? {
            if summary.has_expired() {
                continue;
            }
            for by in summary.notes.into_keys().filter(|by| is_gone(by)) {
                let note = serde_json::Value::Null;
                self.record(thread, EventKind::Noted { by, note }).await?;
            }
        }
        Ok(())
    }

    pub async fn set_context(
        &self,
        thread: ThreadId,
        from: String,
        name: String,
        text: String,
    ) -> Result<()> {
        let item = NewItem {
            id: Id::NextOf(format!("app:{from}")),
            body: Body::App { name, text },
            starts: false,
        };
        let events = vec![];
        self.ask(thread, Command::Tell { events, item }).await
    }

    pub async fn pin(&self, thread: ThreadId, pinned: bool) -> Result<()> {
        self.ask(thread, Command::Pin(pinned)).await
    }

    pub async fn read(&self, thread: ThreadId, upto: u64) -> Result<()> {
        self.ask(thread, Command::Read(upto)).await
    }

    pub async fn unread(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Unread(None)).await
    }

    pub async fn unread_because(&self, thread: ThreadId, why: String) -> Result<()> {
        self.ask(thread, Command::Unread(Some(why))).await
    }

    pub async fn archive(&self, thread: ThreadId, why: Archived) -> Result<()> {
        self.ask(thread, Command::Archive(why)).await
    }

    pub async fn archive_as_thread(&self, thread: ThreadId, from: Sender) -> Result<()> {
        self.ask(thread, Command::ArchiveAsThread(from)).await
    }

    pub async fn expire(&self, thread: ThreadId, archived_at_ms: u64) -> Result<()> {
        self.ask(thread, Command::Expire { archived_at_ms }).await
    }

    pub async fn restore(&self, thread: ThreadId) -> Result<()> {
        let (done, result) = oneshot::channel();
        self.ask(thread, Command::Restore(done)).await?;
        result.await.map_err(|_| WorkerError::Gone)?
    }

    pub async fn clean(
        &self,
        thread: ThreadId,
        cleanup: Option<String>,
        unsaved_policy: UnsavedPolicy,
    ) -> Result<Cleanup> {
        let (done, result) = oneshot::channel();
        let clean = Command::Clean {
            cleanup,
            unsaved_policy,
            done,
        };
        self.ask(thread, clean).await?;
        let cleanup = result.await.map_err(|_| WorkerError::Gone)??;
        if let Cleanup::RemovedInPart(why) = &cleanup
            && !self.summary(thread)?.has_expired()
        {
            let text = format!(
                "Some files of this thread's worktree couldn't be deleted. meh tries again every hour.\n{why}"
            );
            self.record(thread, EventKind::note(text)).await?;
        }
        Ok(cleanup)
    }

    pub async fn forget_folder(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Forget).await
    }

    pub async fn forget_sessions(&self, profile: ProfileId, left: &[Left]) -> Result<Vec<Left>> {
        self.forget_sessions_at(profile, None, left).await
    }

    pub async fn forget_sessions_at(
        &self,
        profile: ProfileId,
        place: Option<SessionPlace>,
        left: &[Left],
    ) -> Result<Vec<Left>> {
        let sessions: Vec<_> = left.iter().map(|its| its.session.clone()).collect();
        let gone = self
            .shared
            .catalog
            .forget_at(profile, place.as_ref(), &sessions)
            .await;
        self.mark_sessions_forgotten(left, gone).await
    }

    async fn mark_sessions_forgotten(
        &self,
        left: &[Left],
        gone: std::result::Result<Vec<String>, String>,
    ) -> Result<Vec<Left>> {
        let gone = gone.map_err(WorkerError::Agent)?;
        let gone = left.iter().filter(|its| gone.contains(&its.session));
        let gone: Vec<_> = gone.cloned().collect();
        let forgets = |store: &mut Store| gone.iter().try_for_each(|its| store.has_forgotten(its));
        self.shared.store.with(forgets)?;
        Ok(gone)
    }

    pub async fn delete(&self, thread: ThreadId) -> Result<()> {
        self.ask(thread, Command::Delete).await?;
        self.shared.clear_live(thread);
        self.threads.lock().unwrap().all.remove(&thread);
        Ok(())
    }

    async fn ask(&self, thread: ThreadId, command: Command) -> Result<()> {
        let wait = self.shared.order(thread, command)?;
        wait.await.map_err(|_| WorkerError::Gone)?
    }
}

fn didnt_fetch(why: String) -> EventKind {
    let sentences = why
        .lines()
        .map(|line| match line.ends_with(['.', '?', '!']) {
            true => line.to_owned(),
            false => format!("{line}."),
        });
    let why = sentences.collect::<Vec<_>>().join(" ");
    EventKind::Note {
        text: format!(
            "meh couldn't fetch the newest commits, so this thread starts from what this computer \
             has. It may be old. {why}"
        ),
        waits_for_you: false,
        permission: None,
    }
}

fn noted(notes: ExtensionMetadata) -> impl Iterator<Item = EventKind> {
    let notes = notes.into_iter();
    notes.map(|(by, note)| EventKind::Noted { by, note })
}

#[cfg(test)]
pub(crate) mod tests;
