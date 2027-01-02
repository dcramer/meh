mod agent;
mod artifact;
mod automations;
mod fixtures;
mod folder;
#[cfg(test)]
mod forward_compat;
mod keys;
mod permissions;
mod rich_thread;
mod screen;
mod skills;
mod spaces;
#[cfg(test)]
mod tests;
mod views;

pub use fixtures::{Pacing, Scenario, UnknownScenario};
pub use views::{Page, pages};

pub fn parse_link(text: &str) -> Option<Scenario> {
    let rest = text.trim().strip_prefix("meh://demo")?;
    let name = rest.trim_matches('/');
    if name.is_empty() {
        return Some(Scenario::Typical);
    }
    name.parse().ok()
}

use automations::AutomationContents;
use fixtures::{Seed, ThreadLog};
use meh_client::{
    link::{BoxFuture, Fake, Link, Pretends, Since, Told, unavailable},
    now_ms,
    thread_artifacts::in_events,
};
use meh_link::{
    api::{
        Endpoint, ErrorCode, Index, Listed, Moved, News, PutAway, SidebarItem, SidebarOrder,
        StartThread, ThreadNews, Threads, TurnPage, Why,
        activity::GetActivity,
        artifacts::{
            ArtifactDisposition, ManageArtifact, ManageArtifactAction, PinArtifact, ReadArtifact,
        },
        connectors::{FinishSignIn, SignInStarted, StartSignIn},
        devices::{GetIndex, GetLoad},
        endpoint::File,
        extensions::{GetDrawing, PinPage},
        family,
        files::GetFile,
        flags::FlagEntry,
        gateway_migration::{
            BlockingThread, BlockingThreads, CancelMove, CheckGateway, CouldBeAt, MoveBlockers,
            MoveGateway,
        },
        icons::GetIcon,
        members::TurnScope,
        notifications::{
            ClearNotifications, FinishedUpdate, ListNotifications, Notification, NotificationPage,
            ReadNotifications, SeeNotifications,
        },
        panel_unseen::MarkPanelSeen,
        permissions::{
            ApprovePermission, DeclinePermission, GetPermission, ReadRequestedSkill,
            ReadRequestedSkillFile,
        },
        profiles::{AddProfile, GetAccounts, ProfileSource},
        projects::{AddProject, AddProjectFrom, AddedProject, RemoveProject},
        provider_keys::{GetKeysCredit, GetKeysModels, TurnKeysAgent, TurnKeysModels},
        settings::{ChangeSettings, SetHeardAs, SetWord},
        sidebar_order::MoveSidebarItem,
        sign_ins::SignInTo,
        skill_sources::{ReadSkill, SetSkills},
        skills::{GetChatSkills, GetProjectSkills, GetThreadSkills},
        terminals::TerminalNews,
        threads::{
            ActOnSuggestion, AdoptThread, AnswerQuestion, ArchiveThread, AsksAThread as _,
            BeginEdit, CancelWait, ChooseModel, ClearGoal, CountExpiring, DeleteThread,
            DeleteThreadWithArtifacts, DeleteThreads, DeleteThreadsWithArtifacts, DetachThread,
            DismissQuestion, DontResume, EditGoal, EditMessage, EventList, ExpireThreads, Expiring,
            FindInThread, FoundInThread, GetBlob, GetThread, GetVersion, GiveSecret,
            InterruptThread, KeepNote, KeepThread, LeaveEdit, LeftAlone, LetTrialRun, ListArchived,
            ListEvents, ListScreens, ListThings, ListTurns, LookInFolder, MarkUnread, MoveMessage,
            PinThread, ReadThread, ReadTurn, RemoveMessage, RenameThread, RestoreThread,
            ResumeGoal, SearchThreads, SearchTitles, SendMessage, SendPaused, StartedThread,
            StopTask, StopThread, StopTrial, ThingPage, ThreadsFound, UseScreen,
        },
        todos::{PutOff, What},
        usage::{GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
        views::{
            ArtifactGlanceItem, ArtifactGlances, ClickInArtifact, ClickInPanel, Clicked, Did,
            GetArtifactGlances, GetPanels, LookAtArtifact, LookAtPage, LookAtPanel, Looked,
            NoteOpened, ReadThreadDetails, Saw, WaitForViews,
        },
    },
    archived::archived,
    client::{ClientError, Paired},
    habitat::HabitatKind,
    pairing::{Bytes, DeviceKind},
    search::{By, Hit, Results, Words},
    shared::{Project, repository_name, setting::Setting},
    system_load::LoadReport,
    thread_search::{titles, with_those_above},
};
use meh_proto::{
    compact_events::{Turn, outline},
    content::{Block, words},
    event::{Archived, BackgroundTask, Event, EventKind, Sender, TurnEnd, Usage},
    excerpt, goal,
    id::{ArtifactId, BlobId, DeviceId, MessageId, SpaceId, ThreadId},
    pr::{PrCard, PrId},
    shown_item::ShownItem,
    thread::Summary,
};
use permissions::Permissions;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use spaces::SpaceContents;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    convert::Infallible,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        watch,
    },
};

const LATER: Duration = Duration::from_secs(1);

struct World {
    scenario: Scenario,
    index: Index,
    threads: HashMap<ThreadId, ThreadLog>,
    usage: UsageKept,
    loads: HashMap<DeviceId, LoadReport>,
    history: Vec<Notification>,
    updates: Vec<FinishedUpdate>,
    flags: Vec<FlagEntry>,
    permissions: Permissions,
    spaces: SpaceContents,
    automations: AutomationContents,
    offline: Option<String>,
    refused: Option<String>,
    is_suspended: bool,
    move_address: Option<String>,
    move_error: Option<String>,
    older_gateway: bool,
    ignored_stops: BTreeSet<ThreadId>,
    stop_error: Option<String>,
    stop_refusals: BTreeMap<ThreadId, (String, bool)>,
    hidden_blockers: BTreeMap<ThreadId, DeviceId>,
    move_blockers_takes: Option<Duration>,
    move_blockers_attempts: usize,
    delayed_requests: usize,
    move_gateway_takes: Option<Duration>,
    stop_takes: Option<Duration>,
    stop_attempts: usize,
    fail_move_blockers: Option<String>,
    fail_next_move_blockers: Option<String>,
    fail_blocker_after_stop: Option<String>,
    stop_requests: Vec<ThreadId>,
    move_requests: Vec<DeviceId>,
    blocker_requests: Vec<DeviceId>,
    clock_ms: u64,
    news: Vec<UnboundedSender<Told>>,
    thread_news: HashMap<ThreadId, Vec<UnboundedSender<ThreadNews>>>,
    has_failed: bool,
    published_artifacts: BTreeMap<ArtifactId, bool>,
}

impl World {
    fn from_seed(scenario: Scenario, seed: Seed) -> Self {
        Self {
            scenario,
            index: seed.index,
            threads: seed.threads,
            usage: seed.usage,
            loads: seed.loads,
            history: seed.history,
            updates: seed.updates,
            flags: seed.flags,
            permissions: seed.permissions,
            spaces: seed.spaces,
            automations: seed.automations,
            offline: seed.initial_offline,
            refused: seed.initial_refused,
            is_suspended: seed.is_suspended,
            move_address: None,
            move_error: None,
            older_gateway: false,
            ignored_stops: BTreeSet::new(),
            stop_error: None,
            stop_refusals: BTreeMap::new(),
            hidden_blockers: BTreeMap::new(),
            move_blockers_takes: None,
            move_blockers_attempts: 0,
            delayed_requests: 0,
            move_gateway_takes: None,
            stop_takes: None,
            stop_attempts: 0,
            fail_move_blockers: None,
            fail_next_move_blockers: None,
            fail_blocker_after_stop: None,
            stop_requests: vec![],
            move_requests: vec![],
            blocker_requests: vec![],
            clock_ms: seed.now_ms,
            news: vec![],
            thread_news: HashMap::new(),
            has_failed: false,
            published_artifacts: BTreeMap::new(),
        }
    }

    fn log(&self, thread: ThreadId) -> Result<&ThreadLog, ClientError> {
        self.threads.get(&thread).ok_or_else(no_thread)
    }

    fn says_first(&self) -> Told {
        if let Some(why) = self.refused.clone() {
            return Told::Refused(why);
        }
        if self.is_suspended {
            return Told::Suspended;
        }
        if let Some(why) = self.offline.clone() {
            return Told::Offline(why);
        }
        let index = Box::new(self.index.clone());
        Told::News(News::All { index })
    }

    fn broadcast(&mut self, told: Told) {
        self.tell(&told);
        if let Told::News(news) = &told {
            for state in self
                .index
                .states_after(std::slice::from_ref(news), self.clock_ms)
            {
                self.index.apply(state.clone());
                self.tell(&Told::News(state));
            }
        }
    }

    fn says_settings(&mut self) {
        let by = self.index.workers.keys().next().copied();
        if let Some(by) = by {
            keys::offer(&mut self.index, by);
        }
        let state = Box::new(self.index.state.clone());
        let questions = self.index.questions.clone();
        let may_answer = self.index.may_answer.clone();
        views::follows(&mut self.index);
        let views = self.index.views.clone();
        self.broadcast(Told::News(News::State {
            state,
            questions,
            may_answer,
            views,
        }));
        let keys = self.index.state.profiles.iter();
        let keys = keys.filter(|(_, its)| its.account.provider_key().is_some());
        for profile in keys.map(|(id, _)| *id).collect::<Vec<_>>() {
            let models = self.index.models.get(&profile).cloned();
            self.broadcast(Told::News(News::Models { profile, models }));
        }
    }

    fn reads_flags(&mut self, ids: &[String], at_ms: u64) {
        let read = self.flags.iter_mut().filter(|is| ids.contains(&is.id));
        for is in read {
            is.read_ms.get_or_insert(at_ms);
        }
        let unread = self.flags.iter().filter(|is| is.read_ms.is_none());
        let unread = unread.cloned().map(FlagEntry::without_evidence).collect();
        if self.index.notifications.flags != unread {
            self.broadcast(Told::News(News::Flags { unread }));
            self.broadcast(Told::News(News::UpdatesFinished { at_ms }));
        }
    }

    fn removes_unread(&mut self, ids: &[String]) {
        let unread = &mut self.index.notifications.unread;
        let removed = unread.extract_if(.., |_, notif| ids.contains(&notif.id));
        for (thread, _) in removed.collect::<Vec<_>>() {
            self.broadcast(Told::News(News::Notified {
                thread,
                notification: None,
            }));
        }
    }

    fn says_todos(&mut self) {
        let todos = self.index.todos.clone();
        self.broadcast(Told::News(News::Todos { todos }));
    }

    fn tell(&mut self, told: &Told) {
        self.news.retain(|tx| match told {
            Told::Reached => tx.send(Told::Reached).is_ok(),
            Told::News(news) => tx.send(Told::News(news.clone())).is_ok(),
            Told::Offline(why) => tx.send(Told::Offline(why.clone())).is_ok(),
            Told::Refused(why) => tx.send(Told::Refused(why.clone())).is_ok(),
            Told::Suspended => tx.send(Told::Suspended).is_ok(),
            Told::TooOld => tx.send(Told::TooOld).is_ok(),
            Told::Moved(paired) => tx.send(Told::Moved(paired.clone())).is_ok(),
        });
    }

    fn deletes(&mut self, thread: ThreadId) {
        self.threads.remove(&thread);
        self.index.threads.remove(&thread);
        self.index.notifications.unread.remove(&thread);
        self.broadcast_thread(thread, ThreadNews::Gone);
        self.broadcast(Told::News(News::ThreadGone { thread }));
        self.update_sidebar_order(SidebarItem::Thread(thread));
    }

    fn update_sidebar_order(&mut self, item: SidebarItem) {
        let mut order = self.index.sidebar_order.clone().unwrap_or_default();
        order.update(item, item.object().section(&self.index));
        self.set_sidebar_order(order);
    }

    fn set_sidebar_order(&mut self, order: SidebarOrder) {
        if self.index.sidebar_order.as_ref() != Some(&order) {
            let news = News::SidebarOrder { order };
            self.index.apply(news.clone());
            self.broadcast(Told::News(news));
        }
    }

    fn broadcast_thread(&mut self, thread: ThreadId, news: ThreadNews) {
        if let Some(listeners) = self.thread_news.get_mut(&thread) {
            listeners.retain(|tx| tx.send(news.clone()).is_ok());
        }
    }
}

#[derive(Clone)]
pub struct Mock(Arc<Inner>);

struct DelayedRequest(Mock);

impl DelayedRequest {
    fn new(mock: &Mock) -> Self {
        mock.lock().delayed_requests += 1;
        Self(mock.clone())
    }
}

impl Drop for DelayedRequest {
    fn drop(&mut self) {
        self.0.lock().delayed_requests -= 1;
    }
}

struct Inner {
    paired: Paired,
    pacing: Pacing,
    ticks: AtomicU64,
    another_answered: watch::Sender<bool>,
    world: Mutex<World>,
}

impl Mock {
    pub fn new(scenario: Scenario, pacing: Pacing) -> Self {
        Self::for_device(scenario, pacing, DeviceKind::App)
    }

    pub fn for_device(scenario: Scenario, pacing: Pacing, kind: DeviceKind) -> Self {
        let seed = fixtures::build(scenario, kind);
        let paired = seed.paired.clone();
        Self(Arc::new(Inner {
            paired,
            pacing,
            ticks: AtomicU64::new(1),
            another_answered: watch::Sender::new(false),
            world: Mutex::new(World::from_seed(scenario, seed)),
        }))
    }

    pub fn link(&self, runtime: Handle) -> Link {
        Link::fake(Arc::new(self.clone()), runtime)
    }

    pub fn pacing(&self) -> Pacing {
        self.0.pacing
    }

    pub fn scenario(&self) -> Scenario {
        self.lock().scenario
    }

    pub fn paired(&self) -> &Paired {
        &self.0.paired
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        let world = self.lock();
        let mut threads: Vec<_> = world
            .index
            .threads
            .iter()
            .map(|(id, listed)| (*id, listed.summary.last_active_ms))
            .collect();
        threads.sort_by_key(|(_, active)| std::cmp::Reverse(*active));
        threads.into_iter().map(|(id, _)| id).collect()
    }

    pub fn go_offline(&self, why: impl Into<String>) {
        let why = why.into();
        let mut world = self.lock();
        world.offline = Some(why.clone());
        world.refused = None;
        world.broadcast(Told::Offline(why));
    }

    pub fn go_online(&self) {
        let mut world = self.lock();
        world.offline = None;
        world.refused = None;
        world.is_suspended = false;
        let index = Box::new(world.index.clone());
        world.broadcast(Told::News(News::All { index }));
    }

    pub fn start_turn(&self, thread: ThreadId) {
        self.append_event(thread, EventKind::TurnStarted);
    }

    pub fn finish_turn(&self, thread: ThreadId) {
        self.append_event(
            thread,
            EventKind::turn_finished(TurnEnd::Interrupted, Usage::default()),
        );
    }

    pub fn move_address(&self, address: impl Into<String>) {
        self.lock().move_address = Some(address.into());
    }

    pub fn fail_move(&self, why: Option<&str>) {
        self.lock().move_error = why.map(str::to_owned);
    }

    pub fn older_gateway(&self) {
        self.lock().older_gateway = true;
    }

    pub fn ignore_stop(&self, thread: ThreadId) {
        self.lock().ignored_stops.insert(thread);
    }

    pub fn unignore_stop(&self, thread: ThreadId) {
        self.lock().ignored_stops.remove(&thread);
    }

    pub fn delay_move_blockers(&self, takes: Option<Duration>) {
        self.lock().move_blockers_takes = takes;
    }

    pub fn delay_move_gateway(&self, takes: Option<Duration>) {
        self.lock().move_gateway_takes = takes;
    }

    pub fn delay_stop(&self, takes: Option<Duration>) {
        self.lock().stop_takes = takes;
    }

    pub fn stop_attempts(&self) -> usize {
        self.lock().stop_attempts
    }

    pub fn blocker_attempts(&self) -> usize {
        self.lock().move_blockers_attempts
    }

    pub fn delayed_requests(&self) -> usize {
        self.lock().delayed_requests
    }

    pub fn fail_move_blockers(&self, why: Option<&str>) {
        self.lock().fail_move_blockers = why.map(str::to_owned);
    }

    pub fn fail_next_move_blockers(&self, why: impl Into<String>) {
        self.lock().fail_next_move_blockers = Some(why.into());
    }

    pub fn fail_blocker_query_after_stop(&self, why: impl Into<String>) {
        self.lock().fail_blocker_after_stop = Some(why.into());
    }

    pub fn fail_stop(&self, why: Option<&str>) {
        self.lock().stop_error = why.map(str::to_owned);
    }

    pub fn space_name(&self, space: SpaceId) -> Option<String> {
        let world = self.lock();
        world.index.spaces.get(&space).map(|its| its.name.clone())
    }

    pub fn refuse_space_updates(&self, why: Option<&str>) {
        self.lock().spaces.update_error = why.map(str::to_owned);
    }

    pub fn refuse_stop(&self, thread: ThreadId, why: impl Into<String>) {
        self.lock()
            .stop_refusals
            .insert(thread, (why.into(), false));
    }

    pub fn allow_stop(&self, thread: ThreadId) {
        self.lock().stop_refusals.remove(&thread);
    }

    pub fn refuse_stop_after_finishing(&self, thread: ThreadId, why: impl Into<String>) {
        self.lock().stop_refusals.insert(thread, (why.into(), true));
    }

    pub fn leave_background(&self, thread: ThreadId) {
        self.append_event(
            thread,
            EventKind::Background {
                tasks: vec![BackgroundTask {
                    id: "left".into(),
                    subject: "a build".into(),
                    since_ms: None,
                    is_left: true,
                    helper: None,
                }],
            },
        );
    }

    pub fn add_hidden_blocker(&self, thread: ThreadId, device: DeviceId) {
        self.lock().hidden_blockers.insert(thread, device);
    }

    pub fn stop_requests(&self) -> Vec<ThreadId> {
        self.lock().stop_requests.clone()
    }

    pub fn move_requests(&self) -> Vec<DeviceId> {
        self.lock().move_requests.clone()
    }

    pub fn blocker_requests(&self) -> Vec<DeviceId> {
        self.lock().blocker_requests.clone()
    }

    pub fn push_alert(&self, thread: ThreadId, why: Why, text: impl Into<String>) {
        let text = text.into();
        let mut world = self.lock();
        let at_ms = self.advance_clock(&mut world);
        let notif = Notification {
            id: format!("notif-{thread}-{}", self.next_tick()),
            thread,
            at_ms,
            came_ms: at_ms,
            read_ms: None,
            what: match why {
                Why::NeedsYou => meh_link::api::notifications::Happened::NeedsYou {
                    text: text.clone(),
                    sign_in: false,
                },
                Why::Failed => {
                    meh_link::api::notifications::Happened::Failed { text: text.clone() }
                }
                Why::Finished => meh_link::api::notifications::Happened::Finished,
            },
        };
        world
            .index
            .notifications
            .unread
            .insert(thread, notif.clone());
        world.history.insert(0, notif.clone());
        world.broadcast(Told::News(News::Notified {
            thread,
            notification: Some(Box::new(notif)),
        }));
        world.broadcast(Told::News(News::Alert {
            thread,
            why,
            text,
            threads: vec![thread],
        }));
    }

    pub(crate) fn next_tick(&self) -> u64 {
        self.0.ticks.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn now(&self) -> u64 {
        let mut world = self.lock();
        self.advance_clock(&mut world)
    }

    pub(crate) fn set_pr(&self, pr: PrId, card: PrCard) {
        let mut world = self.lock();
        world.index.prs.insert(pr.clone(), card.clone());
        world.broadcast(Told::News(News::Pr {
            pr,
            card: Some(Box::new(card)),
        }));
    }

    fn says(
        &self,
        thread: ThreadId,
        content: Vec<Block>,
        id: Option<MessageId>,
        reply_to: Option<meh_proto::event::ReplyTo>,
    ) {
        let text = words(&content);
        let message = EventKind::UserMessage {
            id: id.unwrap_or_else(|| MessageId::made_at(self.now())),
            content,
            device: Some(self.0.paired.device),
            queued: false,
            from: None,
            artifact: None,
            reply_to,
        };
        self.append_event(thread, message);
        if self.scenario() == Scenario::Permissions && text == "Go offline" {
            self.go_offline("macbook is offline (simulated)");
            return;
        }
        agent::respond_to_prompt(self.clone(), thread, text);
    }

    pub(crate) fn append_event(&self, thread: ThreadId, kind: EventKind) -> Option<Event> {
        let mut world = self.lock();
        let at_ms = self.advance_clock(&mut world);
        let (event, mut listed) = {
            let before = world.index.threads.get(&thread)?.clone();
            let log = world.threads.get_mut(&thread)?;
            let event = log.push(at_ms, kind);
            (event, log.listed_after(before))
        };
        listed.asks_permission(world.index.open_permission(thread));
        world.index.threads.insert(thread, listed.clone());
        world.broadcast_thread(
            thread,
            ThreadNews::Event {
                event: event.clone().brief(),
            },
        );
        world.broadcast(Told::News(News::Thread {
            thread,
            listed: Box::new(listed),
        }));
        world.update_sidebar_order(SidebarItem::Thread(thread));
        Some(event)
    }

    fn advance_clock(&self, world: &mut World) -> u64 {
        match self.0.pacing {
            Pacing::Instant => {
                world.clock_ms += 1;
                world.clock_ms
            }
            Pacing::Interactive => {
                let now = now_ms();
                world.clock_ms = world.clock_ms.max(now);
                world.clock_ms
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, World> {
        self.0.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check_online(world: &World) -> Result<(), ClientError> {
        if let Some(why) = &world.refused {
            return Err(ClientError::Refused {
                code: ErrorCode::NotPaired,
                message: why.clone(),
            });
        }
        if world.is_suspended {
            return Err(ClientError::Refused {
                code: ErrorCode::Suspended,
                message: "this device is suspended".into(),
            });
        }
        if world.offline.is_some() {
            return Err(ClientError::Lost);
        }
        Ok(())
    }

    fn handle_ask(&self, name: &'static str, body: Value) -> Result<Value, ClientError> {
        let mut world = self.lock();
        Self::check_online(&world)?;
        match name {
            GetIndex::NAME => reply(&world.index),
            CheckGateway::NAME => {
                let CheckGateway { device } = parse(body)?;
                if !world.index.state.devices.contains_key(&device) {
                    return Err(unavailable());
                }
                let threads = move_blockers(&world, self.0.paired.gateway, device);
                if !threads.is_empty() {
                    let message = format!(
                        "{} is running a thread. Wait for it to finish, or stop it",
                        threads[0].device_name
                    );
                    if world.older_gateway {
                        return Err(ClientError::Refused {
                            code: ErrorCode::Refused,
                            message,
                        });
                    }
                    return Err(ClientError::ThreadsRunning {
                        code: ErrorCode::Refused,
                        message,
                        threads,
                    });
                }
                let address = world
                    .move_address
                    .clone()
                    .unwrap_or_else(|| "127.0.0.1:1".to_owned());
                reply(&CouldBeAt {
                    addresses: vec![address],
                })
            }
            MoveBlockers::NAME => {
                let MoveBlockers { to } = parse(body)?;
                world.blocker_requests.push(to);
                if world.older_gateway {
                    return Err(ClientError::Refused {
                        code: ErrorCode::UnknownRequest,
                        message: "that request doesn't exist".into(),
                    });
                }
                if let Some(why) = world
                    .fail_next_move_blockers
                    .take()
                    .or_else(|| world.fail_move_blockers.clone())
                {
                    return Err(ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: why,
                    });
                }
                let threads = move_blockers(&world, self.0.paired.gateway, to);
                reply(&BlockingThreads { threads })
            }
            MoveGateway::NAME => {
                let MoveGateway { to } = parse(body)?;
                world.move_requests.push(to);
                if let Some(why) = world.move_error.clone() {
                    return Err(ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: why,
                    });
                }
                let threads = move_blockers(&world, self.0.paired.gateway, to);
                if !threads.is_empty() {
                    let message = format!(
                        "{} is running a thread. Wait for it to finish, or stop it",
                        threads[0].device_name
                    );
                    if world.older_gateway {
                        return Err(ClientError::Refused {
                            code: ErrorCode::Refused,
                            message,
                        });
                    }
                    return Err(ClientError::ThreadsRunning {
                        code: ErrorCode::Refused,
                        message,
                        threads,
                    });
                }
                let name = world
                    .index
                    .state
                    .devices
                    .get(&to)
                    .map(|device| device.name.clone())
                    .unwrap_or_default();
                let addresses = world.move_address.clone().into_iter().collect();
                reply(&Moved {
                    gateway: to,
                    key: self.0.paired.gateway_key,
                    name,
                    addresses,
                    certificate: self.0.paired.certificate.clone(),
                })
            }
            CancelMove::NAME => reply(&()),
            GetUsage::NAME => reply(&world.usage),
            GetActivity::NAME => reply(&fixtures::activity(&world.index, &parse(body)?)),
            SearchTitles::NAME => {
                let found = titles(&world.index, &parse(body)?);
                let threads = with_those_above(&world.index.threads, found);
                reply(&ThreadsFound { threads })
            }
            GetThread::NAME => {
                let asked: GetThread = parse(body)?;
                world.log(asked.thread)?;
                let all = &world.index.threads;
                let top = with_those_above(all, [asked.thread]).into_iter().next();
                let mut threads = Threads::from_iter(top);
                for id in threads.keys().copied().collect::<Vec<_>>() {
                    let below = family(all, id).into_iter();
                    threads.extend(below.map(|id| (id, all[&id].clone())));
                }
                reply(&ThreadsFound { threads })
            }
            GetThreadUsage::NAME => {
                let asked: GetThreadUsage = parse(body)?;
                let mut turns = vec![];
                let mut by_profile: BTreeMap<_, Usage> = BTreeMap::new();
                if let Some(log) = world.threads.get(&asked.thread) {
                    for event in &log.events {
                        if let EventKind::TurnFinished { usage, .. } = &event.kind {
                            turns.push(usage.all);
                            by_profile
                                .entry(log.summary.profile)
                                .or_default()
                                .add(&usage.all);
                        }
                    }
                }
                reply(&ThreadUsed {
                    turns,
                    below: vec![],
                    by_profile,
                    time: vec![],
                    ..ThreadUsed::default()
                })
            }
            GetKeysModels::NAME => reply(&keys::listed(now_ms())),
            GetKeysCredit::NAME => reply(&Some(keys::CREDIT)),
            AddProfile::NAME => {
                let AddProfile { id, group, from } = parse(body)?;
                let ProfileSource::Provider {
                    key, name, agents, ..
                } = from
                else {
                    return Err(unavailable());
                };
                keys::add(&mut world.index, id, (name, &key.0), group, &agents);
                world.says_settings();
                reply(&id)
            }
            GetLoad::NAME => {
                let asked: GetLoad = parse(body)?;
                let report = world.loads.get(&asked.device).cloned().unwrap_or_default();
                reply(&report)
            }
            ListArchived::NAME => {
                let asked: ListArchived = parse(body)?;
                let report = world.loads.get(&asked.device);
                let sizes = report.into_iter().flat_map(|its| &its.threads);
                let sizes = sizes.map(|its| (its.thread, its.taken.clone())).collect();
                reply(&archived(&world.index, &sizes, &asked))
            }
            CountExpiring::NAME => {
                let asked: CountExpiring = parse(body)?;
                let now_ms = world.clock_ms;
                let all = world
                    .index
                    .threads
                    .values()
                    .filter(|its| its.target.space().is_none())
                    .map(|its| &its.summary);
                let deletes = asked.expired_days != asked.from_expired_days;
                let ages = all.filter(|its| its.has_expired() == deletes);
                let ages = ages.filter_map(|its| {
                    let archived_at_ms = its.archived.and(its.archived_at_ms);
                    let its = its.expired_at_ms.or(archived_at_ms)?;
                    Some(now_ms.saturating_sub(its) / (24 * 60 * 60 * 1000))
                });
                let days = if deletes {
                    asked.expired_days
                } else {
                    asked.days
                };
                let is_over = |age: &u64| match asked.bytes {
                    Some(_) if !deletes => true,
                    _ => days.is_some_and(|days| *age >= days.into()),
                };
                reply(&Expiring {
                    threads: ages.filter(is_over).count(),
                })
            }
            ExpireThreads::NAME => {
                let asked: ExpireThreads = parse(body)?;
                drop(world);
                for thread in asked.archived_at_ms.into_keys() {
                    self.append_event(thread, EventKind::Expired);
                }
                reply(&LeftAlone::default())
            }
            DeleteThreads::NAME => {
                let asked: DeleteThreads = parse(body)?;
                for thread in asked.archived_at_ms.into_keys() {
                    world.deletes(thread);
                }
                reply(&LeftAlone::default())
            }
            DeleteThreadsWithArtifacts::NAME => {
                let asked: DeleteThreadsWithArtifacts = parse(body)?;
                let roots: Vec<_> = asked.archived_at_ms.keys().copied().collect();
                let (deleting, affected) =
                    meh_client::artifact_store::affected_artifacts_for_threads(&world.index, roots);
                let affected_ids: Vec<_> = affected.into_iter().map(|a| a.id).collect();
                for aid in affected_ids {
                    match asked.disposition {
                        ArtifactDisposition::Delete => {
                            world.index.artifacts.remove(&aid);
                            world.broadcast(Told::News(News::Artifact {
                                artifact: aid,
                                summary: None,
                            }));
                        }
                        ArtifactDisposition::Move { target } => {
                            if let Some(summary) = world.index.artifacts.get_mut(&aid) {
                                summary.owner = target;
                                summary.ownership_generation += 1;
                                let updated = summary.clone();
                                world.broadcast(Told::News(News::Artifact {
                                    artifact: aid,
                                    summary: Some(Box::new(updated)),
                                }));
                            }
                        }
                    }
                }
                for thread in deleting {
                    world.deletes(thread);
                }
                reply(&LeftAlone::default())
            }
            ListNotifications::NAME => {
                let asked: ListNotifications = parse(body)?;
                let copied_keys = fixtures::copied_keys(&world.index, world.clock_ms);
                if asked.only_security {
                    return reply(&NotificationPage {
                        flags: world.flags.clone(),
                        copied_keys,
                        ..NotificationPage::default()
                    });
                }
                let limit = asked.limit.unwrap_or(50);
                let start = asked
                    .after
                    .as_deref()
                    .and_then(|after| world.history.iter().position(|it| it.id == after))
                    .map_or(0, |at| at + 1);
                let items: Vec<_> = world
                    .history
                    .iter()
                    .skip(start)
                    .take(limit)
                    .cloned()
                    .collect();
                let next = (start + items.len() < world.history.len())
                    .then(|| items.last().map(|last| last.id.clone()))
                    .flatten();
                reply(&NotificationPage {
                    items,
                    updates: match start {
                        0 => world.updates.clone(),
                        _ => vec![],
                    },
                    flags: match start {
                        0 => world.flags.clone(),
                        _ => vec![],
                    },
                    copied_keys,
                    next,
                    ..NotificationPage::default()
                })
            }
            NoteOpened::NAME => {
                let asked: NoteOpened = parse(body)?;
                let mut newest_first = world.index.panels_opened.clone().unwrap_or_default();
                if asked.is_newest_in(&mut newest_first) {
                    let news = News::PanelsOpened { newest_first };
                    world.index.apply(news.clone());
                    world.broadcast(Told::News(news));
                }
                reply(&())
            }
            SeeNotifications::NAME => {
                let at_ms = self.advance_clock(&mut world);
                world.index.notifications.seen_ms = at_ms;
                world.broadcast(Told::News(News::NotificationsSeen { at_ms }));
                reply(&())
            }
            ReadNotifications::NAME => {
                let asked: ReadNotifications = parse(body)?;
                let at_ms = self.advance_clock(&mut world);
                for notif in &mut world.history {
                    if asked.ids.contains(&notif.id) {
                        notif.read_ms = Some(at_ms);
                    }
                }
                world.reads_flags(&asked.ids, at_ms);
                world.removes_unread(&asked.ids);
                reply(&())
            }
            ClearNotifications::NAME => {
                let asked: ClearNotifications = parse(body)?;
                let at_ms = self.advance_clock(&mut world);
                world.index.notifications.cleared_ms = at_ms;
                world.history.retain(|notif| !asked.ids.contains(&notif.id));
                world.removes_unread(&asked.ids);
                world.broadcast(Told::News(News::NotificationsCleared { at_ms }));
                reply(&())
            }
            PutOff::NAME => {
                let asked: PutOff = parse(body)?;
                for its in &mut world.index.todos {
                    its.is_put_off |= its.what == asked.what;
                }
                world.says_todos();
                reply(&())
            }
            StartSignIn::NAME => {
                let asked: StartSignIn = parse(body)?;
                let url = format!("{}?code=mock", asked.redirect);
                reply(&SignInStarted { url })
            }
            FinishSignIn::NAME => {
                let asked: FinishSignIn = parse(body)?;
                let to = SignInTo::Connector {
                    connector: asked.connector,
                };
                let todos = &mut world.index.todos;
                todos.retain(|its| its.what != What::SignIn(to));
                world.says_todos();
                if asked.connector == views::shares().into() {
                    views::signs_in_to_share(&mut world.index);
                    world.says_settings();
                }
                reply(&())
            }
            PinThread::NAME => {
                let asked: PinThread = parse(body)?;
                if asked.pinned {
                    automations::promote_if_unpromoted(&mut world, asked.thread);
                }
                drop(world);
                self.append_event(
                    asked.thread,
                    EventKind::Pinned {
                        pinned: asked.pinned,
                    },
                );
                reply(&())
            }
            MoveSidebarItem::NAME => {
                let asked: MoveSidebarItem = parse(body)?;
                let order = asked.order_after(&world.index);
                world.set_sidebar_order(order.map_err(|why| ClientError::Refused {
                    code: ErrorCode::Refused,
                    message: why.to_owned(),
                })?);
                reply(&())
            }
            RenameThread::NAME => {
                let asked: RenameThread = parse(body)?;
                drop(world);
                self.append_event(asked.thread, EventKind::Renamed { title: asked.title });
                reply(&())
            }
            AdoptThread::NAME => {
                let asked: AdoptThread = parse(body)?;
                let parent = world.index.threads.get(&asked.parent);
                let parent = Sender {
                    thread: asked.parent,
                    title: parent
                        .map(|its| its.summary.title.clone())
                        .unwrap_or_default(),
                };
                drop(world);
                let parent = Some(parent);
                self.append_event(asked.thread, EventKind::ParentChanged { parent });
                reply(&())
            }
            DetachThread::NAME => {
                let asked: DetachThread = parse(body)?;
                drop(world);
                self.append_event(asked.thread, EventKind::ParentChanged { parent: None });
                reply(&())
            }
            ChooseModel::NAME => {
                let asked: ChooseModel = parse(body)?;
                drop(world);
                self.append_event(
                    asked.thread,
                    EventKind::ModelChanged {
                        choice: asked.choice,
                    },
                );
                reply(&())
            }
            ChangeSettings::NAME => {
                let asked: ChangeSettings = parse(body)?;
                let at_ms = self.advance_clock(&mut world);
                for change in &asked.changes {
                    let _ = world.index.state.show(change, at_ms);
                }
                world.says_settings();
                reply(&())
            }
            TurnScope::NAME => self.changes_setting::<TurnScope>(&mut world, body),
            TurnKeysAgent::NAME => self.changes_setting::<TurnKeysAgent>(&mut world, body),
            TurnKeysModels::NAME => self.changes_setting::<TurnKeysModels>(&mut world, body),
            SetWord::NAME => self.changes_setting::<SetWord>(&mut world, body),
            SetHeardAs::NAME => self.changes_setting::<SetHeardAs>(&mut world, body),
            PinPage::NAME => self.changes_setting::<PinPage>(&mut world, body),
            PinArtifact::NAME => self.changes_setting::<PinArtifact>(&mut world, body),
            ManageArtifact::NAME => {
                let asked: ManageArtifact = parse(body)?;
                let Some(mut summary) = world.index.artifacts.get(&asked.artifact).cloned() else {
                    return Err(ClientError::Refused {
                        code: ErrorCode::Gone,
                        message: "artifact not found".to_owned(),
                    });
                };
                let at_ms = self.advance_clock(&mut world);
                match asked.action {
                    ManageArtifactAction::Rename { name, icon, .. } => {
                        let clean =
                            meh_proto::artifact::normalize_name(&name).map_err(|message| {
                                ClientError::Refused {
                                    code: ErrorCode::Unreadable,
                                    message,
                                }
                            })?;
                        if let Some(raw) = icon {
                            summary.icon = meh_proto::artifact::normalize_icon(raw.as_deref())
                                .map_err(|message| ClientError::Refused {
                                    code: ErrorCode::Unreadable,
                                    message,
                                })?;
                        }
                        summary.name = clean;
                        summary.updated_at_ms = at_ms;
                    }
                    ManageArtifactAction::Archive => {
                        summary.archived_at_ms.get_or_insert(at_ms);
                        summary.updated_at_ms = at_ms;
                    }
                    ManageArtifactAction::RestoreArchived => {
                        summary.archived_at_ms = None;
                        summary.updated_at_ms = at_ms;
                    }
                    ManageArtifactAction::Move {
                        thread,
                        expected_generation,
                    } => {
                        if summary.ownership_generation != expected_generation {
                            return Err(ClientError::Refused {
                                code: ErrorCode::MovedOn,
                                message: format!(
                                    "artifact was already moved (expected generation {expected_generation}, current is {})",
                                    summary.ownership_generation
                                ),
                            });
                        }
                        if summary.owner != thread {
                            summary.owner = thread;
                            summary.ownership_generation += 1;
                            if world
                                .index
                                .threads
                                .get(&thread)
                                .is_some_and(|t| t.summary.is_sandboxed)
                            {
                                summary.is_sandboxed = true;
                            }
                            summary.updated_at_ms = at_ms;
                        }
                    }
                    ManageArtifactAction::RestoreVersion { .. }
                    | ManageArtifactAction::RestoreCheckpoint { .. } => {
                        summary.updated_at_ms = at_ms;
                    }
                }
                world
                    .index
                    .artifacts
                    .insert(asked.artifact, summary.clone());
                world.broadcast(Told::News(News::Artifact {
                    artifact: asked.artifact,
                    summary: Some(Box::new(summary.clone())),
                }));
                reply(&summary)
            }
            AddProject::NAME => {
                let asked: AddProject = parse(body)?;
                let (name, remote) = match &asked.from {
                    AddProjectFrom::Folder { path, .. } => {
                        let mut parts = path.rsplit(['/', '\\']);
                        let name = parts.find(|part| !part.is_empty());
                        (name.unwrap_or("project"), None)
                    }
                    AddProjectFrom::Remote { remote } => {
                        (repository_name(remote), Some(remote.clone()))
                    }
                };
                world.index.state.projects.insert(
                    asked.project,
                    Project {
                        name: name.to_owned(),
                        remote,
                        ..Project::default()
                    },
                );
                for worker in world.index.workers.values_mut() {
                    if worker.online {
                        worker.projects.has.insert(asked.project);
                    }
                }
                let index = Box::new(world.index.clone());
                world.broadcast(Told::News(News::All { index }));
                reply(&AddedProject {
                    project: asked.project,
                    was_there: false,
                })
            }
            RemoveProject::NAME => {
                let asked: RemoveProject = parse(body)?;
                world.index.state.remove_project(asked.project);
                let index = Box::new(world.index.clone());
                world.broadcast(Told::News(News::All { index }));
                reply(&())
            }
            GetProjectSkills::NAME | GetChatSkills::NAME => {
                reply(&skills::there(&world.index, None))
            }
            GetThreadSkills::NAME => {
                let asked: GetThreadSkills = parse(body)?;
                reply(&skills::there(&world.index, Some(asked.thread)))
            }
            ReadSkill::NAME => reply(&skills::read(&world.index, &parse(body)?)?),
            SetSkills::NAME => {
                skills::set(&mut world.index, &parse(body)?);
                let index = Box::new(world.index.clone());
                world.broadcast(Told::News(News::All { index }));
                reply(&())
            }
            meh_link::api::notifications::SayHere::NAME
            | meh_link::api::notifications::SayWhatRings::NAME
            | meh_link::api::notifications::RegisterPush::NAME => reply(&()),
            ReadArtifact::NAME => {
                let asked: ReadArtifact = parse(body)?;
                let found = world.index.artifacts.get(&asked.artifact).cloned();
                let found = found.map(artifact::read);
                reply(&found.ok_or_else(unavailable)?)
            }
            GetArtifactGlances::NAME => {
                let asked: GetArtifactGlances = parse(body)?;
                let items = if world.published_artifacts.contains_key(&asked.artifact) {
                    vec![ArtifactGlanceItem {
                        extension: views::SHARE.to_owned(),
                        name: "Share publicly".to_owned(),
                        icon: "globe".to_owned(),
                        says: "Public".to_owned(),
                        tone: Some(meh_proto::ui::Tone::Good),
                        failed: false,
                    }]
                } else {
                    vec![ArtifactGlanceItem {
                        extension: views::SHARE.to_owned(),
                        name: "Share publicly".to_owned(),
                        icon: "globe".to_owned(),
                        says: "Share".to_owned(),
                        tone: None,
                        failed: false,
                    }]
                };
                reply(&ArtifactGlances {
                    items,
                    as_of: String::new(),
                })
            }
            LookAtArtifact::NAME => {
                let asked: LookAtArtifact = parse(body)?;
                let published = world.published_artifacts.get(&asked.artifact).copied();
                let sharing = views::shares();
                let is_signed_in = world.index.state.is_signed_in_to_resource(sharing);
                if published.is_none() && is_signed_in == Some(false) {
                    let from = views::from(&world.index, views::SHARE);
                    return reply(&views::wants_a_sign_in_to_share(from));
                }
                reply(&mock_artifact_extension_view(
                    asked.artifact,
                    published,
                    asked.at.as_ref(),
                    views::from(&world.index, views::SHARE),
                ))
            }
            ClickInArtifact::NAME => {
                let asked: ClickInArtifact = parse(body)?;
                let does = asked.action["does"].as_str().unwrap_or_default();
                let include_state = asked.action["about"]["include_state"]
                    .as_bool()
                    .unwrap_or(true);
                let (did, published) = match does {
                    "publish" => {
                        world
                            .published_artifacts
                            .insert(asked.artifact, include_state);
                        (
                            Did::Done {
                                says: Some("Published and copied link".to_owned()),
                                copy: Some(format!(
                                    "https://mehusercontent.com/a/{}",
                                    asked.artifact
                                )),
                                thread: None,
                                but: None,
                                nothing: false,
                            },
                            Some(include_state),
                        )
                    }
                    "unpublish" => {
                        world.published_artifacts.remove(&asked.artifact);
                        (
                            Did::Done {
                                says: Some("Unpublished artifact".to_owned()),
                                copy: None,
                                thread: None,
                                but: None,
                                nothing: false,
                            },
                            None,
                        )
                    }
                    _ => (
                        Did::Done {
                            says: Some("Updated public link".to_owned()),
                            copy: None,
                            thread: None,
                            but: None,
                            nothing: false,
                        },
                        world.published_artifacts.get(&asked.artifact).copied(),
                    ),
                };
                let now = Some(mock_artifact_extension_view(
                    asked.artifact,
                    published,
                    asked.at.as_ref(),
                    views::from(&world.index, views::SHARE),
                ));
                reply(&Clicked { did, now })
            }
            LookAtPage::NAME => {
                let LookAtPage {
                    extension,
                    page: _,
                    of,
                    at,
                    page_hash,
                    ..
                } = parse(body)?;
                let on = (extension.as_str(), of.into());
                let page =
                    views::html_page::look(&world.index, on, page_hash.as_deref(), world.clock_ms);
                if let Some(looked) = page {
                    return reply(&looked);
                }
                let at = at.as_ref();
                if views::signs_in_elsewhere(at) {
                    let now_ms = self.advance_clock(&mut world);
                    views::signs_in(&mut world.index, now_ms);
                    let index = Box::new(world.index.clone());
                    world.broadcast(Told::News(News::All { index }));
                }
                let fails = views::fails_once(at) && !world.has_failed;
                world.has_failed = fails;
                reply(&match fails {
                    true => views::fails(&world.index),
                    false => views::look_at_page(&world.index, &world.threads, at),
                })
            }
            StartThread::NAME => {
                drop(world);
                self.start(parse(body)?)
            }
            GetPermission::NAME
            | ReadRequestedSkill::NAME
            | ReadRequestedSkillFile::NAME
            | ApprovePermission::NAME
            | DeclinePermission::NAME => {
                drop(world);
                self.handle_permission_ask(name, body)
            }
            _ if spaces::handles(name) => {
                drop(world);
                self.handle_space_ask(name, body)
            }
            _ if automations::handles(name) => {
                drop(world);
                self.handle_automation_ask(name, body)
            }
            _ => {
                drop(world);
                self.handle_thread_ask(name, body)
            }
        }
    }

    fn handle_thread_ask(&self, name: &'static str, body: Value) -> Result<Value, ClientError> {
        #[derive(Deserialize)]
        struct About {
            thread: ThreadId,
        }
        let Ok(About { thread }) = parse(body.clone()) else {
            return Err(unavailable());
        };
        let known = {
            let world = self.lock();
            world.threads.contains_key(&thread) || world.hidden_blockers.contains_key(&thread)
        };
        if !known {
            return Err(no_thread());
        }
        match name {
            GetPanels::NAME => {
                let world = self.lock();
                reply(&views::panels(&world.index, world.log(thread)?))
            }
            LookAtPanel::NAME => {
                let world = self.lock();
                let asked: LookAtPanel = parse(body)?;
                reply(&views::look(
                    &world.index,
                    world.log(thread)?,
                    &asked,
                    world.clock_ms,
                ))
            }
            ReadThreadDetails::NAME => {
                let world = self.lock();
                let asked: ReadThreadDetails = parse(body)?;
                reply(&views::html_page::details(
                    &world.index,
                    &asked,
                    world.clock_ms,
                ))
            }
            ClickInPanel::NAME => {
                let ClickInPanel { action, .. } = parse(body)?;
                let did = match views::says(&action) {
                    Some(text) => {
                        self.says(thread, vec![Block::text(text)], None, None);
                        Did::DONE
                    }
                    None => Did::Changed,
                };
                reply(&Clicked { did, now: None })
            }
            ListScreens::NAME => reply(&screen::open(self.lock().log(thread)?)),
            UseScreen::NAME => reply(&screen::answer(&parse(body)?)),
            LookInFolder::NAME => {
                let LookInFolder { look, .. } = parse(body)?;
                reply(&folder::see(self.lock().log(thread)?, &look))
            }
            ListThings::NAME => {
                let asked: ListThings = parse(body)?;
                let all = in_events(&self.lock().log(thread)?.events);
                let total = all.len();
                let is_wanted = |it: &ShownItem| {
                    asked.before.is_none_or(|before| it.at < before) && it.has(&asked.words)
                };
                let mut items: Vec<_> = all.into_iter().filter(is_wanted).collect();
                let limit = asked.limit.unwrap_or(ListThings::MOST);
                let has_more = items.len() > limit;
                items.truncate(limit);
                let next = items.last().filter(|_| has_more).map(|last| last.at);
                reply(&ThingPage { items, total, next })
            }
            ListTurns::NAME => {
                let ListTurns { before, limit, .. } = parse(body)?;
                let limit = limit.unwrap_or(meh_client::thread_cache::TURNS_AT_FIRST);
                reply(&Self::turn_page(self.lock().log(thread)?, before, limit))
            }
            ReadTurn::NAME => {
                let ReadTurn { seq, .. } = parse(body)?;
                let turns = turns_of(&self.lock().log(thread)?.events);
                let mut turns = turns.into_iter();
                let turn = turns.find(|turn| turn.first <= seq && seq <= turn.last);
                reply(&turn.ok_or_else(|| ClientError::Refused {
                    code: ErrorCode::Gone,
                    message: "that turn isn't there".into(),
                })?)
            }
            ListEvents::NAME => {
                let asked: ListEvents = parse(body)?;
                let limit = if asked.whole { Some(1) } else { asked.limit };
                let world = self.lock();
                let later = world.log(thread)?.events.iter();
                let later = later.filter(|event| event.seq > asked.after);
                let items = later.take(limit.unwrap_or(usize::MAX)).cloned().collect();
                reply(&EventList {
                    items,
                    next: None,
                    widgets: BTreeMap::new(),
                })
            }
            FindInThread::NAME => {
                let asked: FindInThread = parse(body)?;
                let world = self.lock();
                let events = world.log(thread)?.events.iter().rev();
                let events = events.take_while(|event| event.seq > asked.after);
                let Ok(found) = FoundInThread::among(&asked.words, events.map(Ok::<_, Infallible>));
                reply(&found)
            }
            SendMessage::NAME => {
                let SendMessage {
                    id,
                    content,
                    reply_to,
                    ..
                } = parse(body)?;
                automations::promote_if_unpromoted(&mut self.lock(), thread);
                let goal = goal::set_by(&content).map(str::to_owned);
                self.says(thread, content, Some(id), reply_to);
                if let Some(text) = goal {
                    self.append_event(thread, EventKind::GoalSet { id, text });
                }
                reply(&())
            }
            AnswerQuestion::NAME => {
                let AnswerQuestion {
                    question, answer, ..
                } = parse(body)?;
                self.append_event(
                    thread,
                    EventKind::Answered {
                        id: question,
                        answer: answer.clone(),
                        device: self.0.paired.device,
                        queued: false,
                        from: None,
                    },
                );
                self.isnt_unread(thread);
                let got_it = format!("Got it (“{answer}”).");
                agent::respond_to_answer(self.clone(), thread, got_it);
                reply(&())
            }
            DismissQuestion::NAME => {
                let asked: DismissQuestion = parse(body)?;
                let dismissed = {
                    let world = self.lock();
                    let listed = world.index.threads.get(&thread);
                    listed.and_then(|its| asked.command().changes(&its.summary))
                };
                if let Some(dismissed) = dismissed {
                    self.append_event(thread, dismissed);
                }
                self.isnt_unread(thread);
                reply(&())
            }
            EditGoal::NAME | ResumeGoal::NAME | ClearGoal::NAME => {
                let listed = self.lock().index.threads.get(&thread).cloned();
                let summary = listed.ok_or_else(no_thread)?.summary;
                let command = match name {
                    EditGoal::NAME => parse::<EditGoal>(body)?.command(),
                    ResumeGoal::NAME => parse::<ResumeGoal>(body)?.command(),
                    _ => parse::<ClearGoal>(body)?.command(),
                };
                if let Some(event) = command.changes(&summary) {
                    self.append_event(thread, event);
                }
                reply(&())
            }
            GiveSecret::NAME => {
                let GiveSecret { request, value, .. } = parse(body)?;
                let open = {
                    let world = self.lock();
                    let listed = world.index.threads.get(&thread);
                    listed.and_then(|its| its.summary.secret.clone())
                };
                let device = self.0.paired.device;
                let (id, minutes) = (request, open.as_ref().map_or(0, |its| its.minutes));
                let name = open.map(|its| its.name).unwrap_or_default();
                let until_ms = self.now() + u64::from(minutes) * 60_000;
                let got_it = match value {
                    Some(_) => format!("I have {name}."),
                    None => format!("I'll do without {name}."),
                };
                self.append_event(
                    thread,
                    match value {
                        Some(_) => EventKind::SecretGiven {
                            id,
                            path: format!("/home/dana/.meh/files/{thread}/secrets/{name}"),
                            until_ms,
                            name,
                            device,
                        },
                        None => EventKind::SecretDeclined { id, name, device },
                    },
                );
                self.isnt_unread(thread);
                self.append_event(thread, EventKind::TurnStarted);
                agent::respond_to_answer(self.clone(), thread, got_it);
                reply(&())
            }
            StopThread::NAME => {
                let (ignored, hidden, refused) = {
                    let mut world = self.lock();
                    world.stop_requests.push(thread);
                    if let Some(why) = world.fail_blocker_after_stop.take() {
                        world.fail_next_move_blockers = Some(why);
                    }
                    if let Some(why) = world.stop_error.clone() {
                        return Err(ClientError::Refused {
                            code: ErrorCode::Refused,
                            message: why,
                        });
                    }
                    let refused = world.stop_refusals.get(&thread).cloned();
                    let hidden = world.hidden_blockers.remove(&thread).is_some();
                    let ignored = world.ignored_stops.contains(&thread);
                    (ignored, hidden, refused)
                };
                if let Some((why, finish)) = refused {
                    if finish {
                        self.append_event(
                            thread,
                            EventKind::turn_finished(TurnEnd::Interrupted, Usage::default()),
                        );
                        self.append_event(thread, EventKind::Background { tasks: vec![] });
                    }
                    return Err(ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: why,
                    });
                }
                if !hidden && !ignored {
                    self.append_event(
                        thread,
                        EventKind::turn_finished(TurnEnd::Interrupted, Usage::default()),
                    );
                    self.append_event(thread, EventKind::Background { tasks: vec![] });
                }
                reply(&())
            }
            ReadThread::NAME | MarkUnread::NAME => {
                let unread = name == MarkUnread::NAME;
                let because = None;
                let was_unread = !unread
                    && self
                        .lock()
                        .index
                        .threads
                        .get(&thread)
                        .is_some_and(|listed| listed.summary.unread.is_some());
                let event = self.append_event(thread, EventKind::Unread { unread, because });
                if !unread {
                    if was_unread && let Some(event) = event {
                        self.changes_listed(thread, |listed| listed.read_at_ms = Some(event.at_ms));
                    }
                    self.isnt_unread(thread);
                }
                reply(&())
            }
            MarkPanelSeen::NAME => {
                let asked: MarkPanelSeen = parse(body)?;
                self.changes_listed(thread, |listed| listed.sees(&asked.what));
                reply(&())
            }
            ArchiveThread::NAME => {
                let why = Archived::ByHand;
                self.append_event(thread, EventKind::archived(why));
                reply(&PutAway::default())
            }
            RestoreThread::NAME => {
                self.append_event(thread, EventKind::Restored);
                reply(&())
            }
            DeleteThread::NAME => {
                self.lock().deletes(thread);
                reply(&())
            }
            DeleteThreadWithArtifacts::NAME => {
                let asked: DeleteThreadWithArtifacts = parse(body)?;
                let mut world = self.lock();
                let (_, affected) = meh_client::artifact_store::affected_artifacts_for_threads(
                    &world.index,
                    [thread],
                );
                let affected_ids: Vec<_> = affected.into_iter().map(|a| a.id).collect();
                for aid in affected_ids {
                    match asked.disposition {
                        ArtifactDisposition::Delete => {
                            world.index.artifacts.remove(&aid);
                            world.broadcast(Told::News(News::Artifact {
                                artifact: aid,
                                summary: None,
                            }));
                        }
                        ArtifactDisposition::Move { target } => {
                            if let Some(summary) = world.index.artifacts.get_mut(&aid) {
                                summary.owner = target;
                                summary.ownership_generation += 1;
                                let updated = summary.clone();
                                world.broadcast(Told::News(News::Artifact {
                                    artifact: aid,
                                    summary: Some(Box::new(updated)),
                                }));
                            }
                        }
                    }
                }
                world.deletes(thread);
                reply(&())
            }
            ActOnSuggestion::NAME
            | CancelWait::NAME
            | DontResume::NAME
            | EditMessage::NAME
            | InterruptThread::NAME
            | BeginEdit::NAME
            | LeaveEdit::NAME
            | SendPaused::NAME
            | KeepNote::NAME
            | KeepThread::NAME
            | LetTrialRun::NAME
            | MoveMessage::NAME
            | RemoveMessage::NAME
            | StopTask::NAME
            | StopTrial::NAME => reply(&()),
            _ => Err(unavailable()),
        }
    }

    fn finds_accounts(&self, body: Value) -> BoxFuture<Result<Value, ClientError>> {
        let answer = parse::<GetAccounts>(body).and_then(|asked| {
            let on = self.lock().index.state.device_name(asked.device);
            let found = fixtures::found_on(&on).ok_or_else(unavailable)?;
            Ok((asked.device, reply(&found)?))
        });
        let gateway = self.0.paired.gateway;
        let another_answered = self.0.another_answered.clone();
        Box::pin(async move {
            let (device, found) = answer?;
            if device == gateway {
                let mut another = another_answered.subscribe();
                let _ = another.wait_for(|has| *has).await;
                tokio::time::sleep(LATER).await;
            } else {
                another_answered.send_replace(true);
            }
            Ok(found)
        })
    }

    fn handle_picture(&self, thread: ThreadId, blob: BlobId) -> Result<Pretends, ClientError> {
        let world = self.lock();
        Self::check_online(&world)?;
        let blob = world.log(thread)?.blobs.get(&blob).cloned();
        let (mime, bytes) = blob.ok_or_else(|| ClientError::Refused {
            code: ErrorCode::Gone,
            message: "blob not found".into(),
        })?;
        Ok(folder::whole(mime, bytes))
    }

    fn changes_listed(&self, thread: ThreadId, change: impl FnOnce(&mut Listed)) {
        let mut world = self.lock();
        let Some(listed) = world.index.threads.get_mut(&thread) else {
            return;
        };
        change(listed);
        let listed = Box::new(listed.clone());
        world.broadcast(Told::News(News::Thread { thread, listed }));
    }

    fn isnt_unread(&self, thread: ThreadId) {
        let mut world = self.lock();
        if meh_client::permissions::waiting_title(&world.index, thread).is_some() {
            return;
        }
        if world.index.notifications.unread.remove(&thread).is_some() {
            world.broadcast(Told::News(News::Notified {
                thread,
                notification: None,
            }));
        }
    }

    fn start(&self, start: StartThread) -> Result<Value, ClientError> {
        let mut world = self.lock();
        let at_ms = self.advance_clock(&mut world);
        let worker = world
            .index
            .workers
            .iter()
            .find(|(_, info)| info.online)
            .map(|(id, _)| *id)
            .unwrap_or(self.0.paired.gateway);
        let title = excerpt::title(start.title.as_deref(), &start.content);
        let first = Event {
            seq: 1,
            at_ms,
            kind: EventKind::Created {
                title,
                profile: start.profile,
                choice: start.choice,
                parent: start.parent,
                is_sandboxed: start.habitat == Some(HabitatKind::Sandbox),
            },
        };
        let summary = Summary::start(&first).map_err(|e| ClientError::Unreadable(e.to_string()))?;
        let mut log = ThreadLog {
            worker,
            target: start.target,
            events: vec![first],
            summary,
            blobs: HashMap::new(),
        };
        let prompt = words(&start.content);
        let message_id = start.message.unwrap_or_else(|| MessageId::made_at(at_ms));
        log.push(
            at_ms + 1,
            EventKind::UserMessage {
                id: message_id,
                content: start.content,
                device: Some(self.0.paired.device),
                queued: false,
                from: start.sender,
                artifact: None,
                reply_to: None,
            },
        );
        let listed = log.listed();
        world.threads.insert(start.id, log);
        world.index.threads.insert(start.id, listed.clone());
        world.broadcast(Told::News(News::Thread {
            thread: start.id,
            listed: Box::new(listed),
        }));
        if let Some(source) = &start.prompt_source
            && let Some(project) = start.target.project()
            && world.index.state.remember_prompt_project(source, project)
        {
            world.says_settings();
        }
        drop(world);
        agent::respond_to_prompt(self.clone(), start.id, prompt);
        reply(&StartedThread {
            thread: start.id,
            device: Some(worker),
        })
    }

    fn changes_setting<S: Setting + DeserializeOwned>(
        &self,
        world: &mut World,
        body: Value,
    ) -> Result<Value, ClientError> {
        let asked: S = parse(body)?;
        let at_ms = self.advance_clock(world);
        let _ = world.index.state.show(&asked, at_ms);
        world.says_settings();
        reply(&())
    }

    fn turn_page(log: &ThreadLog, before: Option<u64>, limit: usize) -> TurnPage {
        let all = turns_of(&log.events).into_iter();
        let eligible: Vec<_> = all
            .filter(|turn| before.is_none_or(|seq| turn.last < seq))
            .collect();
        let keep = eligible.len().saturating_sub(limit.max(1));
        let turns: Vec<_> = eligible.into_iter().skip(keep).collect();
        let older = turns.first().filter(|_| keep > 0).map(|turn| turn.first);
        TurnPage {
            summary: log.summary.clone(),
            turns,
            before: older,
            widgets: BTreeMap::new(),
            widgets_complete: false,
        }
    }
}

impl Fake for Mock {
    fn frame(&self, asked: &meh_link::api::screen::FollowScreen) -> Option<meh_link::api::Frame> {
        screen::frame(self.lock().log(asked.thread).ok()?, asked)
    }

    fn agent(
        &self,
        asked: &meh_link::api::screen::FollowScreen,
    ) -> Option<meh_link::api::AgentIsAt> {
        screen::agent(self.lock().log(asked.thread).ok()?, asked)
    }

    fn paired(&self) -> &Paired {
        &self.0.paired
    }

    fn ask(&self, name: &'static str, body: Value) -> BoxFuture<Result<Value, ClientError>> {
        let waits = name == ListScreens::NAME && body["after"] == screen::AT;
        if waits || name == WaitForViews::NAME {
            return Box::pin(std::future::pending());
        }
        if name == GetAccounts::NAME && self.scenario() == Scenario::Accounts {
            return self.finds_accounts(body);
        }
        if name == MoveBlockers::NAME {
            let takes = self.lock().move_blockers_takes;
            if let Some(takes) = takes {
                self.lock().move_blockers_attempts += 1;
                let delayed = DelayedRequest::new(self);
                return Box::pin(async move {
                    tokio::time::sleep(takes).await;
                    delayed.0.handle_ask(name, body)
                });
            }
        }
        if name == MoveGateway::NAME {
            let takes = self.lock().move_gateway_takes;
            if let Some(takes) = takes {
                let mock = self.clone();
                return Box::pin(async move {
                    tokio::time::sleep(takes).await;
                    mock.handle_ask(name, body)
                });
            }
        }
        if name == StopThread::NAME {
            let takes = self.lock().stop_takes;
            if let Some(takes) = takes {
                self.lock().stop_attempts += 1;
                let delayed = DelayedRequest::new(self);
                return Box::pin(async move {
                    tokio::time::sleep(takes).await;
                    delayed.0.handle_thread_ask(name, body)
                });
            }
        }
        let takes = views::takes(name, &body);
        let answer = self.handle_ask(name, body);
        Box::pin(async move {
            if let Some(takes) = takes {
                tokio::time::sleep(takes).await;
            }
            answer
        })
    }

    fn file(&self, name: &'static str, body: Value) -> BoxFuture<Result<File, ClientError>> {
        let found = match name {
            GetDrawing::NAME => Some(File {
                mime: "image/png".to_owned(),
                bytes: Bytes(keys::DRAWING.to_vec()),
            }),
            GetIcon::NAME => parse::<GetIcon>(body)
                .ok()
                .and_then(|asked| self.lock().spaces.icon(&asked.sum))
                .map(|bytes| File {
                    mime: "image/png".to_owned(),
                    bytes: Bytes(bytes),
                }),
            _ => None,
        };
        Box::pin(async { found.ok_or_else(unavailable) })
    }

    fn passed(&self, name: &'static str, body: Value) -> Result<Pretends, ClientError> {
        match name {
            GetBlob::NAME => {
                let GetBlob { thread, blob, .. } = parse(body)?;
                self.handle_picture(thread, blob)
            }
            GetVersion::NAME => {
                let GetVersion { thread, blob, .. } = parse(body)?;
                self.handle_picture(thread, blob)
            }
            GetFile::NAME => folder::passes(&parse::<GetFile>(body)?.link).ok_or_else(unavailable),
            _ => Err(unavailable()),
        }
    }

    fn follow(&self) -> UnboundedReceiver<Told> {
        let (tx, rx) = unbounded_channel();
        let mut world = self.lock();
        let _ = tx.send(world.says_first());
        world.news.push(tx);
        rx
    }

    fn follow_thread(&self, thread: ThreadId, since: Since) -> UnboundedReceiver<ThreadNews> {
        let (tx, rx) = unbounded_channel();
        let mut world = self.lock();
        let mut asks = world.permissions.values();
        if Self::check_online(&world).is_err() || asks.any(|it| it.is_out_of_reach(thread)) {
            let _ = tx.send(ThreadNews::Offline);
        } else if let Some(log) = world.threads.get(&thread) {
            if matches!(since, Since::Newest { after: 0, .. }) {
                let page = Self::turn_page(log, None, meh_client::thread_cache::TURNS_AT_FIRST);
                let _ = tx.send(ThreadNews::Turns {
                    page: Box::new(page),
                });
            } else {
                let after = match since {
                    Since::Start => 0,
                    Since::Newest { after, .. } => after,
                };
                for event in log.events.iter().filter(|e| e.seq > after) {
                    let _ = tx.send(ThreadNews::Event {
                        event: event.clone().brief(),
                    });
                }
            }
            let _ = tx.send(ThreadNews::CaughtUp);
            world.thread_news.entry(thread).or_default().push(tx);
        } else {
            let _ = tx.send(ThreadNews::Gone);
        }
        rx
    }

    fn search(&self, search: &SearchThreads) -> UnboundedReceiver<Result<Results, ClientError>> {
        let (tx, rx) = unbounded_channel();
        let world = self.lock();
        let needle = search.words.trim().to_ascii_lowercase();
        let mut by_worker: HashMap<DeviceId, Vec<Hit>> = HashMap::new();
        for (&thread, log) in &world.threads {
            if !log.target.is_shown_if(search.knows_spaces) {
                continue;
            }
            if !search.matches_target(log.target) {
                continue;
            }
            let mut matches = vec![];
            if needle.is_empty() || log.summary.title.to_ascii_lowercase().contains(&needle) {
                let found = find_ranges(&log.summary.title, &needle);
                matches.push(Words {
                    seq: 1,
                    at_ms: log.summary.last_active_ms,
                    line: log.summary.title.clone(),
                    found,
                    by: By::Thread,
                });
            }
            for event in &log.events {
                let (by, text) = match &event.kind {
                    EventKind::UserMessage { content, .. } => (By::You, words(content)),
                    EventKind::AgentMessage { content, .. } => (By::Agent, words(content)),
                    EventKind::Asked { question, .. } => (By::Agent, question.clone()),
                    _ => continue,
                };
                if !needle.is_empty() && text.to_ascii_lowercase().contains(&needle) {
                    let found = find_ranges(&text, &needle);
                    matches.push(Words {
                        seq: event.seq,
                        at_ms: event.at_ms,
                        line: text,
                        found,
                        by,
                    });
                }
            }
            if let Some(best) = matches.first().cloned() {
                let more = matches.into_iter().skip(1).take(3).collect();
                by_worker
                    .entry(log.worker)
                    .or_default()
                    .push(Hit { thread, best, more });
            }
        }
        for (worker, hits) in by_worker {
            let found = hits.iter().map(|hit| hit.thread);
            let threads = with_those_above(&world.index.threads, found);
            let _ = tx.send(Ok(Results::Hits {
                worker,
                hits,
                threads,
            }));
        }
        let _ = tx.send(Ok(Results::Done));
        rx
    }

    fn follow_terminal(&self, _: DeviceId, _: &str) -> UnboundedReceiver<TerminalNews> {
        let (tx, rx) = unbounded_channel();
        let printed = b"$ echo 'Mock terminal session'\r\nMock terminal session\r\n$ ";
        let _ = tx.send(TerminalNews::Output {
            at: 0,
            bytes: Bytes(printed.to_vec()),
            so_far: true,
        });
        rx
    }
}

fn move_blockers(world: &World, gateway: DeviceId, to: DeviceId) -> Vec<BlockingThread> {
    let listed = world.index.threads.iter().filter(|(_, listed)| {
        listed.summary.blocks_move() && (listed.worker == gateway || listed.worker == to)
    });
    let mut threads: Vec<_> = listed
        .map(|(thread, listed)| BlockingThread {
            thread: *thread,
            title: listed.summary.title.clone(),
            device: listed.worker,
            device_name: world.index.state.device_name(listed.worker),
        })
        .collect();
    let hidden = world
        .hidden_blockers
        .iter()
        .filter(|(_, device)| **device == gateway || **device == to);
    threads.extend(hidden.map(|(thread, device)| BlockingThread {
        thread: *thread,
        title: String::new(),
        device: *device,
        device_name: world.index.state.device_name(*device),
    }));
    threads.sort_by_key(|listed| listed.thread);
    threads
}

fn no_thread() -> ClientError {
    ClientError::Refused {
        code: ErrorCode::NoThread,
        message: "thread not found".into(),
    }
}

fn turns_of(events: &[Event]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = vec![];
    let mut current: Vec<Event> = vec![];
    for event in events {
        let starts_turn = matches!(event.kind, EventKind::UserMessage { .. })
            && current
                .iter()
                .any(|seen| matches!(seen.kind, EventKind::UserMessage { .. }));
        if starts_turn {
            turns.push(make_turn(std::mem::take(&mut current)));
        }
        current.push(event.clone());
    }
    if !current.is_empty() {
        turns.push(make_turn(current));
    }
    turns
}

fn make_turn(events: Vec<Event>) -> Turn {
    let first = events.first().map_or(0, |e| e.seq);
    let last = events.last().map_or(0, Event::last_seq);
    Turn {
        first,
        last,
        events: outline(events),
        checked_out: None,
    }
}

fn find_ranges(haystack: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    if needle.is_empty() {
        return vec![];
    }
    let lower = haystack.to_ascii_lowercase();
    let mut ranges = vec![];
    let mut from = 0;
    while let Some(at) = lower[from..].find(needle) {
        let start = from + at;
        let end = start + needle.len();
        ranges.push(start..end);
        from = end;
    }
    ranges
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, ClientError> {
    serde_json::from_value(value).map_err(|e| ClientError::Unreadable(e.to_string()))
}

fn reply(value: &impl Serialize) -> Result<Value, ClientError> {
    serde_json::to_value(value).map_err(|e| ClientError::Unreadable(e.to_string()))
}

fn mock_artifact_extension_view(
    artifact: ArtifactId,
    published: Option<bool>,
    at: Option<&Value>,
    from: String,
) -> Looked {
    use meh_proto::ui::{Around, Button, Choice, Tone, View};
    use serde_json::json;

    let view = if let Some(included_state) = published {
        let url = format!("https://mehusercontent.com/a/{artifact}");
        let data_label = if included_state {
            "Data included"
        } else {
            "Data excluded"
        };
        View::Column {
            children: vec![
                View::Status {
                    label: "Public · v2".to_owned(),
                    tone: Some(Tone::Good),
                    detail: Some(format!("{data_label} · Expires Jan 29, 2027")),
                },
                View::CopyField {
                    value: url.clone(),
                    label: None,
                    open: Some(url),
                    primary: true,
                },
                View::Buttons {
                    buttons: vec![
                        Button::new("Unpublish", json!({ "does": "unpublish" }))
                            .danger()
                            .confirm("Take down this public link?"),
                        Button::new(
                            "New link",
                            json!({ "does": "publish", "about": { "include_state": included_state } }),
                        )
                        .quiet()
                        .confirm("Replace this public link? The old one stops working."),
                        Button::new(
                            "Extend 30 days",
                            json!({ "does": "update", "about": { "include_state": included_state } }),
                        ),
                    ],
                },
            ],
        }
    } else {
        let include_state = at
            .and_then(|v| v.get("include_state"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        View::Column {
            children: vec![
                View::Quiet {
                    text: "Anyone with the secret link on mehusercontent.com can view a static snapshot for 30 days.".to_owned(),
                },
                View::Pick {
                    label: "Data".to_owned(),
                    choices: vec![
                        Choice {
                            label: "Include current data (1 KB)".to_owned(),
                            value: json!({ "include_state": true }),
                        },
                        Choice {
                            label: "Exclude data (empty template)".to_owned(),
                            value: json!({ "include_state": false }),
                        },
                    ],
                    chosen: Some(json!({ "include_state": include_state })),
                    does: None,
                    none: None,
                    create: None,
                    detail: None,
                },
                View::Buttons {
                    buttons: vec![
                        Button::new(
                            "Make public",
                            json!({
                                "does": "publish",
                                "about": { "include_state": include_state }
                            }),
                        )
                        .primary(),
                    ],
                },
            ],
        }
    };
    Looked {
        is: Saw::View(Box::new(view)),
        around: Around::default(),
        from,
        as_of: String::new(),
        page: None,
    }
}
