mod agent;
mod fixtures;
#[cfg(test)]
mod tests;

pub use fixtures::{Pacing, Scenario, UnknownScenario};

pub fn parse_link(text: &str) -> Option<Scenario> {
    let rest = text.trim().strip_prefix("meh://demo")?;
    let name = rest.trim_matches('/');
    if name.is_empty() {
        return Some(Scenario::Typical);
    }
    name.parse().ok()
}

use crate::{
    link::{BoxFuture, Fake, Link, Since, Told, unavailable},
    now_ms,
};
use fixtures::{Seed, ThreadLog};
use meh_link::{
    api::{
        Endpoint, ErrorCode, ForThread, Index, News, PutAway, SkillsThere, StartThread,
        TerminalChunk, ThreadCommand, ThreadNews, TurnPage, Why, WorkerCommand,
        devices::{GetIndex, GetLoad},
        notifications::{
            ClearNotifications, ListNotifications, Notification, NotificationPage,
            ReadNotifications, SeeNotifications,
        },
        projects::{AddProject, AddProjectFrom, AddedProject, RemoveProject},
        settings::ChangeSettings,
        skills::{GetProjectSkills, GetThreadSkills},
        threads::{ChooseModel, PinThread, RenameThread},
        usage::{GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
    },
    client::{ClientError, Paired},
    load::LoadReport,
    search::{By, Hit, Results, Search, Words},
    shared::Project,
};
use meh_proto::{
    content::Block,
    event::{Archived, Event, EventKind, TurnEnd, Usage},
    id::{BlobId, DeviceId, MessageId, ThreadId},
    outline::{Turn, outline},
    pr::{PrCard, PrId},
    skills::Skill,
    thread::Summary,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

struct World {
    scenario: Scenario,
    index: Index,
    threads: HashMap<ThreadId, ThreadLog>,
    usage: UsageKept,
    loads: HashMap<DeviceId, LoadReport>,
    history: Vec<Notification>,
    offline: Option<String>,
    refused: Option<String>,
    clock_ms: u64,
    news: Vec<UnboundedSender<Told>>,
    thread_news: HashMap<ThreadId, Vec<UnboundedSender<ThreadNews>>>,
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
            offline: seed.initial_offline,
            refused: seed.initial_refused,
            clock_ms: seed.now_ms,
            news: vec![],
            thread_news: HashMap::new(),
        }
    }

    fn broadcast(&mut self, told: Told) {
        self.news.retain(|tx| match &told {
            Told::News(news) => tx.send(Told::News(news.clone())).is_ok(),
            Told::Offline(why) => tx.send(Told::Offline(why.clone())).is_ok(),
            Told::Refused(why) => tx.send(Told::Refused(why.clone())).is_ok(),
            Told::Suspended(why) => tx.send(Told::Suspended(why.clone())).is_ok(),
            Told::TooOld => tx.send(Told::TooOld).is_ok(),
            Told::Moved(paired) => tx.send(Told::Moved(paired.clone())).is_ok(),
        });
    }

    fn broadcast_thread(&mut self, thread: ThreadId, news: ThreadNews) {
        if let Some(listeners) = self.thread_news.get_mut(&thread) {
            listeners.retain(|tx| tx.send(news.clone()).is_ok());
        }
    }
}

#[derive(Clone)]
pub struct Mock(Arc<Inner>);

struct Inner {
    paired: Paired,
    pacing: Pacing,
    ticks: AtomicU64,
    world: Mutex<World>,
}

impl Mock {
    pub fn new(scenario: Scenario, pacing: Pacing) -> Self {
        let seed = fixtures::build(scenario, pacing);
        let paired = seed.paired.clone();
        Self(Arc::new(Inner {
            paired,
            pacing,
            ticks: AtomicU64::new(1),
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
        let index = Box::new(world.index.clone());
        world.broadcast(Told::News(News::All { index }));
    }

    pub fn refuse(&self, why: impl Into<String>) {
        let why = why.into();
        let mut world = self.lock();
        world.refused = Some(why.clone());
        world.broadcast(Told::Refused(why));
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

    pub fn reset(&self, scenario: Scenario) {
        let seed = fixtures::build(scenario, self.0.pacing);
        let mut world = self.lock();
        world.scenario = scenario;
        world.index = seed.index;
        world.threads = seed.threads;
        world.usage = seed.usage;
        world.loads = seed.loads;
        world.history = seed.history;
        world.offline = seed.initial_offline;
        world.refused = seed.initial_refused;
        world.clock_ms = seed.now_ms;
        if let Some(why) = world.refused.clone() {
            world.broadcast(Told::Refused(why));
        } else if let Some(why) = world.offline.clone() {
            world.broadcast(Told::Offline(why));
        } else {
            let index = Box::new(world.index.clone());
            world.broadcast(Told::News(News::All { index }));
        }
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

    pub(crate) fn append_event(&self, thread: ThreadId, kind: EventKind) -> Option<Event> {
        let mut world = self.lock();
        let at_ms = self.advance_clock(&mut world);
        let (event, listed) = {
            let log = world.threads.get_mut(&thread)?;
            let event = log.push(at_ms, kind);
            (event, log.listed())
        };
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
            GetUsage::NAME => reply(&world.usage),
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
                })
            }
            GetLoad::NAME => {
                let asked: GetLoad = parse(body)?;
                let report = world.loads.get(&asked.device).cloned().unwrap_or_default();
                reply(&report)
            }
            ListNotifications::NAME => {
                let asked: ListNotifications = parse(body)?;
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
                reply(&NotificationPage { items, next })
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
                let mut changed = vec![];
                for notif in &mut world.history {
                    if asked.ids.contains(&notif.id) {
                        notif.read_ms = Some(at_ms);
                    }
                }
                world.index.notifications.unread.retain(|thread, notif| {
                    let remove = asked.ids.contains(&notif.id);
                    if remove {
                        changed.push(*thread);
                    }
                    !remove
                });
                for thread in changed {
                    world.broadcast(Told::News(News::Notified {
                        thread,
                        notification: None,
                    }));
                }
                reply(&())
            }
            ClearNotifications::NAME => {
                let asked: ClearNotifications = parse(body)?;
                let at_ms = self.advance_clock(&mut world);
                world.index.notifications.cleared_ms = at_ms;
                let mut changed = vec![];
                world.history.retain(|notif| !asked.ids.contains(&notif.id));
                world.index.notifications.unread.retain(|thread, notif| {
                    let remove = asked.ids.contains(&notif.id);
                    if remove {
                        changed.push(*thread);
                    }
                    !remove
                });
                for thread in changed {
                    world.broadcast(Told::News(News::Notified {
                        thread,
                        notification: None,
                    }));
                }
                world.broadcast(Told::News(News::NotificationsCleared { at_ms }));
                reply(&())
            }
            PinThread::NAME => {
                let asked: PinThread = parse(body)?;
                drop(world);
                self.append_event(
                    asked.thread,
                    EventKind::Pinned {
                        pinned: asked.pinned,
                    },
                );
                reply(&())
            }
            RenameThread::NAME => {
                let asked: RenameThread = parse(body)?;
                drop(world);
                self.append_event(asked.thread, EventKind::Renamed { title: asked.title });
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
                let state = Box::new(world.index.state.clone());
                let newest = world.index.newest;
                let questions = world.index.questions.clone();
                let may_answer = world.index.may_answer.clone();
                world.broadcast(Told::News(News::State {
                    state,
                    newest,
                    questions,
                    may_answer,
                }));
                reply(&())
            }
            AddProject::NAME => {
                let asked: AddProject = parse(body)?;
                let name = match &asked.from {
                    AddProjectFrom::Folder { path, .. } => path
                        .rsplit(['/', '\\'])
                        .find(|part| !part.is_empty())
                        .unwrap_or("project")
                        .to_owned(),
                    AddProjectFrom::Remote { remote } => remote
                        .rsplit(['/', ':'])
                        .next()
                        .unwrap_or("project")
                        .trim_end_matches(".git")
                        .to_owned(),
                };
                let remote = match &asked.from {
                    AddProjectFrom::Remote { remote } => Some(remote.clone()),
                    AddProjectFrom::Folder { .. } => None,
                };
                world.index.state.projects.insert(
                    asked.project,
                    Project {
                        name,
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
            GetProjectSkills::NAME | GetThreadSkills::NAME => {
                let skills = world
                    .index
                    .skills
                    .values()
                    .flat_map(|known| known.skills.iter())
                    .map(|skill| Skill {
                        name: skill.name.clone(),
                        about: skill.about.clone(),
                    })
                    .collect();
                reply(&SkillsThere {
                    skills,
                    is_all: true,
                    is_looking: false,
                })
            }
            meh_link::api::notifications::SayHere::NAME => reply(&()),
            _ => Err(unavailable()),
        }
    }

    fn handle_tell_thread(
        &self,
        thread: ThreadId,
        command: ForThread,
    ) -> Result<Value, ClientError> {
        {
            let world = self.lock();
            Self::check_online(&world)?;
            if !world.threads.contains_key(&thread) {
                return Err(ClientError::Refused {
                    code: ErrorCode::NoThread,
                    message: "thread not found".into(),
                });
            }
        }
        match command {
            ForThread::Panels(_) => reply(&Vec::<meh_proto::ui::Tab>::new()),
            ForThread::UnsavedFolders(_) => reply(&Vec::<meh_link::api::UnsavedFolder>::new()),
            ForThread::SeeScreens(_) => reply(&meh_link::api::Open::default()),
            ForThread::ThreadCommand(command) => match command {
                ThreadCommand::Send {
                    id, content, from, ..
                } => {
                    let message_id = id.unwrap_or_else(|| MessageId::made_at(self.now()));
                    let text = plain_text(&content);
                    self.append_event(
                        thread,
                        EventKind::UserMessage {
                            id: message_id,
                            content,
                            device: Some(self.0.paired.device),
                            queued: false,
                            from,
                        },
                    );
                    agent::respond_to_prompt(self.clone(), thread, text);
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Answer { question, answer } => {
                    self.append_event(
                        thread,
                        EventKind::Answered {
                            id: question,
                            answer: answer.clone(),
                            device: self.0.paired.device,
                            queued: false,
                        },
                    );
                    {
                        let mut world = self.lock();
                        if world.index.notifications.unread.remove(&thread).is_some() {
                            world.broadcast(Told::News(News::Notified {
                                thread,
                                notification: None,
                            }));
                        }
                    }
                    agent::respond_to_answer(self.clone(), thread, answer);
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Interrupt => {
                    self.append_event(
                        thread,
                        EventKind::TurnFinished {
                            end: TurnEnd::Interrupted,
                            usage: Usage::default().into(),
                        },
                    );
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Pin { pinned } => {
                    self.append_event(thread, EventKind::Pinned { pinned });
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Rename { title } => {
                    self.append_event(thread, EventKind::Renamed { title });
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Choose { choice } => {
                    self.append_event(thread, EventKind::ModelChanged { choice });
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Read { .. } => {
                    self.append_event(
                        thread,
                        EventKind::Unread {
                            unread: false,
                            because: None,
                        },
                    );
                    let mut world = self.lock();
                    if world.index.notifications.unread.remove(&thread).is_some() {
                        world.broadcast(Told::News(News::Notified {
                            thread,
                            notification: None,
                        }));
                    }
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Unread => {
                    self.append_event(
                        thread,
                        EventKind::Unread {
                            unread: true,
                            because: None,
                        },
                    );
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Archive { .. } => {
                    self.append_event(
                        thread,
                        EventKind::Archived {
                            why: Archived::ByHand,
                        },
                    );
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Restore => {
                    self.append_event(thread, EventKind::Restored);
                    reply(&Option::<PutAway>::None)
                }
                ThreadCommand::Delete => {
                    let mut world = self.lock();
                    world.threads.remove(&thread);
                    world.index.threads.remove(&thread);
                    world.index.notifications.unread.remove(&thread);
                    world.broadcast_thread(thread, ThreadNews::Gone);
                    world.broadcast(Told::News(News::ThreadGone { thread }));
                    reply(&Option::<PutAway>::None)
                }
                _ => reply(&Option::<PutAway>::None),
            },
            _ => Err(unavailable()),
        }
    }

    fn turn_page(log: &ThreadLog, before: Option<u64>, limit: usize) -> TurnPage {
        let all = turns_of(&log.events);
        let eligible: Vec<_> = match before {
            Some(seq) => all.into_iter().filter(|turn| turn.last < seq).collect(),
            None => all,
        };
        let keep = eligible.len().saturating_sub(limit.max(1));
        let turns: Vec<_> = eligible.into_iter().skip(keep).collect();
        let older = (keep > 0)
            .then(|| turns.first().map(|turn| turn.first))
            .flatten();
        TurnPage {
            summary: log.summary.clone(),
            turns,
            before: older,
        }
    }
}

impl Fake for Mock {
    fn paired(&self) -> &Paired {
        &self.0.paired
    }

    fn ask(&self, name: &'static str, body: Value) -> BoxFuture<Result<Value, ClientError>> {
        let answer = self.handle_ask(name, body);
        Box::pin(async move { answer })
    }

    fn start_thread(&self, start: StartThread) -> BoxFuture<Result<ThreadId, ClientError>> {
        let created = (|| {
            let mut world = self.lock();
            Self::check_online(&world)?;
            let at_ms = self.advance_clock(&mut world);
            let worker = world
                .index
                .workers
                .iter()
                .find(|(_, info)| info.online)
                .map(|(id, _)| *id)
                .unwrap_or(self.0.paired.gateway);
            let title = start
                .title
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| title_from(&start.content));
            let first = Event {
                seq: 1,
                at_ms,
                kind: EventKind::Created {
                    title,
                    profile: start.profile,
                    choice: start.choice,
                    parent: start.parent,
                },
            };
            let summary =
                Summary::start(&first).map_err(|e| ClientError::Unreadable(e.to_string()))?;
            let mut log = ThreadLog {
                worker,
                project: start.project,
                events: vec![first],
                summary,
                blobs: HashMap::new(),
            };
            let prompt = plain_text(&start.content);
            let message_id = start.message.unwrap_or_else(|| MessageId::made_at(at_ms));
            log.push(
                at_ms + 1,
                EventKind::UserMessage {
                    id: message_id,
                    content: start.content,
                    device: Some(self.0.paired.device),
                    queued: false,
                    from: start.sender,
                },
            );
            let listed = log.listed();
            world.threads.insert(start.id, log);
            world.index.threads.insert(start.id, listed.clone());
            world.broadcast(Told::News(News::Thread {
                thread: start.id,
                listed: Box::new(listed),
            }));
            Ok((start.id, prompt))
        })();
        if let Ok((thread, prompt)) = &created {
            agent::respond_to_prompt(self.clone(), *thread, prompt.clone());
        }
        Box::pin(async move { created.map(|(id, _)| id) })
    }

    fn tell_thread(
        &self,
        thread: ThreadId,
        command: ForThread,
    ) -> BoxFuture<Result<Value, ClientError>> {
        let answer = self.handle_tell_thread(thread, command);
        Box::pin(async move { answer })
    }

    fn tell_worker(
        &self,
        _worker: DeviceId,
        _command: WorkerCommand,
    ) -> BoxFuture<Result<Value, ClientError>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn turns(
        &self,
        thread: ThreadId,
        before: Option<u64>,
        limit: usize,
    ) -> BoxFuture<Result<TurnPage, ClientError>> {
        let answer = {
            let world = self.lock();
            match Self::check_online(&world) {
                Err(error) => Err(error),
                Ok(()) => match world.threads.get(&thread) {
                    Some(log) => Ok(Self::turn_page(log, before, limit)),
                    None => Err(ClientError::Refused {
                        code: ErrorCode::NoThread,
                        message: "thread not found".into(),
                    }),
                },
            }
        };
        Box::pin(async move { answer })
    }

    fn turn(&self, thread: ThreadId, at: u64) -> BoxFuture<Result<Option<Turn>, ClientError>> {
        let answer = {
            let world = self.lock();
            match Self::check_online(&world) {
                Err(error) => Err(error),
                Ok(()) => Ok(world.threads.get(&thread).and_then(|log| {
                    turns_of(&log.events)
                        .into_iter()
                        .find(|turn| turn.first <= at && at <= turn.last)
                })),
            }
        };
        Box::pin(async move { answer })
    }

    fn events(&self, thread: ThreadId, after: u64) -> BoxFuture<Result<Vec<Event>, ClientError>> {
        let answer = {
            let world = self.lock();
            match Self::check_online(&world) {
                Err(error) => Err(error),
                Ok(()) => Ok(world
                    .threads
                    .get(&thread)
                    .map(|log| {
                        log.events
                            .iter()
                            .filter(|event| event.seq > after)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default()),
            }
        };
        Box::pin(async move { answer })
    }

    fn blob(
        &self,
        thread: ThreadId,
        blob: BlobId,
    ) -> BoxFuture<Result<(String, Vec<u8>), ClientError>> {
        let answer = {
            let world = self.lock();
            match Self::check_online(&world) {
                Err(error) => Err(error),
                Ok(()) => world
                    .threads
                    .get(&thread)
                    .and_then(|log| log.blobs.get(&blob).cloned())
                    .ok_or_else(|| ClientError::Refused {
                        code: ErrorCode::NoThread,
                        message: "blob not found".into(),
                    }),
            }
        };
        Box::pin(async move { answer })
    }

    fn follow(&self) -> UnboundedReceiver<Told> {
        let (tx, rx) = unbounded_channel();
        let mut world = self.lock();
        if let Some(why) = world.refused.clone() {
            let _ = tx.send(Told::Refused(why));
        } else if let Some(why) = world.offline.clone() {
            let _ = tx.send(Told::Offline(why));
        } else {
            let _ = tx.send(Told::News(News::All {
                index: Box::new(world.index.clone()),
            }));
        }
        world.news.push(tx);
        rx
    }

    fn follow_thread(&self, thread: ThreadId, since: Since) -> UnboundedReceiver<ThreadNews> {
        let (tx, rx) = unbounded_channel();
        let mut world = self.lock();
        if world.offline.is_some() || world.refused.is_some() {
            let _ = tx.send(ThreadNews::Offline);
        } else if let Some(log) = world.threads.get(&thread) {
            match since {
                Since::Start => {
                    for event in &log.events {
                        let _ = tx.send(ThreadNews::Event {
                            event: event.clone().brief(),
                        });
                    }
                }
                Since::Newest(after) => {
                    if after == 0 {
                        let page = Self::turn_page(log, None, crate::copies::TURNS_AT_FIRST);
                        let _ = tx.send(ThreadNews::Turns {
                            page: Box::new(page),
                        });
                    } else {
                        for event in log.events.iter().filter(|e| e.seq > after) {
                            let _ = tx.send(ThreadNews::Event {
                                event: event.clone().brief(),
                            });
                        }
                    }
                }
            }
            let _ = tx.send(ThreadNews::CaughtUp);
            world.thread_news.entry(thread).or_default().push(tx);
        } else {
            let _ = tx.send(ThreadNews::Gone);
        }
        rx
    }

    fn search(&self, search: &Search) -> UnboundedReceiver<Result<Results, ClientError>> {
        let (tx, rx) = unbounded_channel();
        let world = self.lock();
        let needle = search.words.trim().to_ascii_lowercase();
        let mut by_worker: HashMap<DeviceId, Vec<Hit>> = HashMap::new();
        for (&thread, log) in &world.threads {
            if let Some(project) = search.project
                && log.project != project
            {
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
                    EventKind::UserMessage { content, .. } => (By::You, plain_text(content)),
                    EventKind::AgentMessage { content, .. } => (By::Agent, plain_text(content)),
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
            let _ = tx.send(Ok(Results::Hits { worker, hits }));
        }
        let _ = tx.send(Ok(Results::Done));
        rx
    }

    fn follow_terminal(
        &self,
        _worker: DeviceId,
        _terminal: String,
    ) -> UnboundedReceiver<TerminalChunk> {
        let (tx, rx) = unbounded_channel();
        let _ = tx.send(TerminalChunk {
            at: 0,
            bytes: meh_link::pairing::Bytes(
                b"$ echo 'Mock terminal session'\r\nMock terminal session\r\n$ ".to_vec(),
            ),
        });
        rx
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
        if starts_turn && !current.is_empty() {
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
    }
}

fn plain_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn title_from(blocks: &[Block]) -> String {
    let text = plain_text(blocks);
    let line = text.lines().next().unwrap_or("New thread").trim();
    if line.is_empty() {
        return "New thread".into();
    }
    let truncated: String = line.chars().take(60).collect();
    truncated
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
