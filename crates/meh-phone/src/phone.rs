use crate::{
    ask::{Ask, Asked, Does, PageOf, WhileLocked},
    handed::{AllHanded, Handed},
    keys::{self, Keys},
    last::{self, Last},
    load::DeviceLoad,
    lock::{self, Lock, Moment},
    models::{self, Models},
    naming::name_to_pair_with,
    notifications::{self, Notifications},
    older_drafts,
    outside::{FromOutside, Outside},
    paired,
    panel::{
        self, Click, Panel,
        html_page::{Confirmed, HtmlView},
        large::{Large, Opens as OpensThing, ShownId},
        overview::{Around as AroundList, is_only_for_a_computer},
    },
    profiles,
    savings::{self, Savings},
    screens::{
        Eye, Screens, Which,
        glass::{Does as OnGlass, Glass, Wants as FromGlass},
        locked,
    },
    sign_ins::{self, Goes, ISNT_OPEN, SignIns},
    skills,
    speech::{Speech, YourWords},
    starting::Starting,
    todos,
    usage::Usage,
    view,
    writing::{self, Writing},
    you::You,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use jiff::tz::TimeZone;
use meh_client::{
    acts::{Act, Ended},
    answers::Answer,
    asks::how_to_resume,
    blocks::{self, Clip},
    board::{Board, Changed, FilledIn, Happened, Notice, Problem, Stores},
    compose,
    conversation::{Around, Came, Conversation, Framed, Own, View, Waiting, Wants},
    copies::Copies,
    door::Door,
    drafts::{self, Brings, Of, Written},
    fence::{Fence, Gates},
    files::{self, Linked, Opened},
    html_page::{GATEWAY_IS_AWAY, PAGE_IS_GONE, PageAction, PageLocation, RequestRef},
    link::{Following, Link, Network, Told, forget_this_app, needs_a_newer_mehd},
    look::{Look, Theme},
    mock::{Mock, Pacing, Scenario},
    now_ms,
    outbox::is_starting,
    overview::Row,
    query::SAYS_LOADING_AFTER,
    said::{self, BlockRef, Opens},
    saving::Went,
    search::{Looking, Typed},
    shut_out::{ShutOut, ShutOutStore},
    sidebar,
    skills::Offers,
    speech::Words,
    tabs::Key,
    tells::{Host, Platform},
    to_thread::ToThread,
    views::{CHANGE, Clicks, FILE, SharedDid, needs_a_newer_gateway, what_opens},
    words::sentence,
};
use meh_link::{
    api::{
        InTurn, Input, News, OnScreen, Said, Scope, ScreenRef, StartThread, Whose,
        agents::InstallAgent,
        notifications::SayHere,
        profiles::{AddProfile, GetAccounts, GroupProfile, RemoveProfile, RenameProfile},
        screen::FollowScreen,
        settings::{Change, SetHeardAs, SetWord},
        sign_ins::SignInTo,
        threads::{
            ArchiveThread, ChooseModel, DetachThread, MarkUnread, PinThread, RenameThread,
            RestoreThread, ThreadsFound, UseScreen,
        },
        updates::{CheckAgent, UpdateAgent},
        views::{ClickInPanel, Clicked, Did},
    },
    client::{ClientError, Paired},
    habitat::{HabitatKind, Wanted},
    keys::DeviceKey,
    reporting,
    shared::{PromptSource, Where},
};
use meh_proto::{
    content::Block,
    extension::{ExtensionId, Notes},
    goal,
    id::{DeviceId, FileId, MessageId, ProfileId, ProjectId, ThreadId},
    thing::{At, Thing},
    words,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::MissedTickBehavior,
};

const EARLY: usize = 50;

const A_MINUTE: Duration = Duration::from_secs(60);

pub type Ear = Arc<dyn Fn(String) + Send + Sync>;

pub struct Phone {
    asks: UnboundedSender<Asked>,
    ear: Ear,
    fence: Arc<Mutex<Fence>>,
    glass: Arc<Mutex<Glass>>,
    speech: Speech,
    _network: Network,
}

const LEFT: &str = "This phone left its gateway";
const DOESNT_MANAGE: &str = "Sign in on your computer";
const ON_YOUR_COMPUTER: &str = "Open that in meh on your computer";
const ISNT_PAIRED: &str = "This phone isn't paired with a gateway yet";
const ISNT_THERE: &str = "That isn't open any more";

enum Done {
    Paired(u64, Result<Box<(Paired, DeviceKey)>, String>, Option<u64>),
    Forgot(Option<u64>),
    UsedScreen(
        Which,
        InTurn,
        Option<meh_screens::view::Side>,
        Result<Option<Said>, ClientError>,
    ),
    Titles(String, Result<ThreadsFound, ClientError>),
    DoorOpened(Option<u64>, Option<ProfileId>, Result<Door, String>),
    AgentSignInBegan(ProfileId, Option<Ended<u64>>),
    CodeSent(ProfileId, Option<u64>, Option<Ended<()>>),
    Opened(ThreadId, Result<Opened, String>),
    Clicked(ThreadId, Option<Ended<Clicked>>),
    HtmlActionEnded(RequestRef, ThreadId, SharedDid, Option<Ended<Clicked>>),
    HtmlDetailsRead(RequestRef, Result<Value, String>),
    PictureFailed(ThreadId, String),
    KeptBlock(Result<PathBuf, String>),
    Went(u64, Went),
    Attached(Option<u64>, Of, u64, Result<drafts::Arrived, String>),
    Waited,
}

#[derive(Clone, PartialEq)]
enum Standing {
    Unpaired,
    Connecting,
    Online,
    Offline(String),
    Suspended,
    Removed(String),
    TooOld,
}

impl Phone {
    pub fn start(home: PathBuf, ear: Ear, eye: Eye) -> io::Result<Self> {
        std::fs::create_dir_all(&home)?;
        reporting::resume(&home);
        let network = Network::start()?;
        let (asks, heard) = unbounded_channel();
        for old in ["sidebar.json", "arrived.json", "folded.json"] {
            let _ = std::fs::remove_file(home.join(old));
        }
        let stores = paired::stores_in(&home)?;
        let glass = Arc::<Mutex<Glass>>::default();
        let screens = Screens::seen_through(glass.clone());
        let words = YourWords::default();
        let speech = Speech::start(&home, ear.clone(), &network.handle(), words.clone());
        let runtime = network.handle();
        let (mut actor, outcomes) = Actor::new(home, (ear.clone(), eye), runtime, stores, screens);
        actor.words = words;
        let fence = actor.fence.clone();
        network.handle().spawn(actor.run(heard, outcomes));
        Ok(Self {
            glass,
            asks,
            ear,
            fence,
            speech,
            _network: network,
        })
    }

    pub fn speech(&self) -> &Speech {
        &self.speech
    }

    pub fn glass(&self, asked: &str) -> Option<String> {
        let does = serde_json::from_str::<OnGlass>(asked);
        let does = does.inspect_err(|error| tracing::warn!("odd on the glass: {error}"));
        let now = Instant::now();
        let mut glass = locked(&self.glass);
        let wants = glass.does(does.ok()?, now);
        if let Some((thread, by, id)) = glass.which().cloned() {
            for want in wants {
                let screen = ScreenRef {
                    by: by.clone(),
                    id: id.clone(),
                };
                let ask = match want {
                    FromGlass::Uses(input) => Ask::UseScreen {
                        thread,
                        screen,
                        inputs: vec![input],
                    },
                    FromGlass::AsksAbout((x, y)) => Ask::WhatIs {
                        thread,
                        screen,
                        x,
                        y,
                    },
                    FromGlass::Keeps(text) => Ask::WriteNote { thread, text },
                };
                drop(self.asks.send(Asked { id: None, ask }));
            }
        }
        serde_json::to_string(&glass.drawn(now)).ok()
    }

    pub fn raise_fence(&self) -> u16 {
        let mut fence = self.fence.lock().unwrap_or_else(PoisonError::into_inner);
        fence.raise_again();
        fence.port()
    }

    pub fn fence(&self) -> u16 {
        let fence = self.fence.lock().unwrap_or_else(PoisonError::into_inner);
        fence.port()
    }

    pub fn ask(&self, asked: &str) {
        match serde_json::from_str::<Asked>(asked) {
            Ok(asked) => drop(self.asks.send(asked)),
            Err(error) => {
                let id = serde_json::from_str::<Value>(asked)
                    .ok()
                    .and_then(|it| it["id"].as_u64());
                let said = json!({"heard": "reply", "id": id, "error": format!("the app asked something odd: {error}")});
                (self.ear)(said.to_string());
            }
        }
    }
}

const ABOVE_THE_COMPOSER: f32 = 8.;

pub struct ToApp {
    pub ear: Ear,
    pub of: Option<PageOf>,
}

impl View for ToApp {
    fn run(&self, script: &str) {
        (self.ear)(json!({"heard": "page", "js": script, "of": self.of}).to_string());
    }

    fn reload(&self) {
        (self.ear)(json!({"heard": "reload_page", "of": self.of}).to_string());
    }
}

fn conversation(
    ear: Ear,
    copies: Copies,
    gates: Gates,
) -> (Conversation<ToApp>, UnboundedReceiver<Came>) {
    let (mut page, came) = page(ToApp { ear, of: None }, copies, gates);
    page.set_inset(ABOVE_THE_COMPOSER, false);
    (page, came)
}

fn page(to: ToApp, copies: Copies, gates: Gates) -> (Conversation<ToApp>, UnboundedReceiver<Came>) {
    let own = Own {
        host: Host {
            platform: Platform::Mobile,
            runs_pages: true,
        },
        frames: "meh-app://frame/".into(),
        gates,
        this_device: "this phone",
        traces: false,
    };
    Conversation::new(to, own, copies)
}

fn waits(waiting: Waiting, is_shown: bool) -> &'static str {
    match waiting {
        Waiting::Loading if !is_shown => "loading",
        Waiting::No | Waiting::Loading => "no",
        Waiting::Offline if is_shown => "away",
        Waiting::Offline => "offline",
        Waiting::Gone => "gone",
        Waiting::Crashed => "crashed",
    }
}

fn around(look: Look) -> Around {
    Around {
        look,
        pace: 1.,
        workers_here: BTreeSet::new(),
    }
}

struct Actor {
    words: YourWords,
    fence: Arc<Mutex<Fence>>,
    lock: Lock,
    you: You,
    told_new: Option<Value>,
    large: Option<Large<ToApp>>,
    file_meta: std::collections::BTreeMap<String, (String, u64)>,
    galleries: std::collections::BTreeMap<String, (Vec<meh_client::said::GalleryItem>, usize)>,
    gallery_seq: u64,
    home: PathBuf,
    mock: Option<Mock>,
    ear: Ear,
    eye: Eye,
    screens: Screens,
    lacks: Vec<Option<String>>,
    runtime: Handle,
    board: Board,
    starting: Starting,
    models: Models,
    looking: Looking,
    usage: Usage,
    load: DeviceLoad,
    keys: Keys,
    panel: Panel,
    html: HtmlView,
    arriving: BTreeMap<Of, usize>,
    draft_generations: BTreeMap<Of, u64>,
    offers: Offers,
    standing: Standing,
    shut_out: ShutOutStore,
    pairing_attempt: u64,
    last_heard_ms: Option<u64>,
    writing: Writing,
    told_outbox: usize,
    has_synced: bool,
    news: Option<Following<Told>>,
    page: Conversation<ToApp>,
    waiting: Option<(ThreadId, &'static str)>,
    can_dismiss: bool,
    copies: Copies,
    done: UnboundedSender<Done>,
    outside: Outside,
    dirty: bool,
    notifications: Notifications,
    look: Look,
    sign_ins: SignIns,
    savings: Savings,
    handed: AllHanded,
}

struct Outcomes {
    done: UnboundedReceiver<Done>,
    happened: UnboundedReceiver<Happened>,
    came: UnboundedReceiver<Came>,
}

async fn after(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

async fn comes(large: Option<&mut Large<ToApp>>) -> Came {
    match large {
        Some(large) => large.comes().await,
        None => std::future::pending().await,
    }
}

async fn next<T>(following: Option<&mut Following<T>>) -> Option<T> {
    match following {
        Some(following) => following.news.recv().await,
        None => std::future::pending().await,
    }
}

fn frame(page: Framed) -> Value {
    json!({"policy": page.policy, "bytes": STANDARD.encode(page.html)})
}

fn answer_to(id: Option<u64>, answer: Result<Value, String>) -> Value {
    match answer {
        Ok(value) => json!({"heard": "reply", "id": id, "ok": value}),
        Err(error) => json!({"heard": "reply", "id": id, "error": error}),
    }
}

fn copied(block: &Block, bytes: Vec<u8>, handed: &Handed) -> io::Result<Value> {
    Ok(match blocks::clip(block, bytes) {
        Clip::Picture { mime, bytes } => {
            json!({"heard": "copy", "mime": mime, "picture": handed.over(&bytes)?})
        }
        Clip::Text(text) => json!({"heard": "copy", "text": text}),
    })
}

impl Actor {
    fn new(
        home: PathBuf,
        (ear, eye): (Ear, Eye),
        runtime: Handle,
        stores: Stores,
        screens: Screens,
    ) -> (Self, Outcomes) {
        let copies = Copies::ahead(&stores.local, EARLY);
        let (board, happened) = Board::new(stores);
        let fence = Fence::raise();
        let (page, came) = conversation(ear.clone(), copies.clone(), fence.gates());
        let html = ear.clone();
        let (done, finished) = unbounded_channel();
        let actor = Self {
            words: YourWords::default(),
            fence: Arc::new(Mutex::new(fence)),
            lock: Lock::load(lock::file(&home)),
            you: You::were_in(Last::load(last::file(&home))),
            told_new: None,
            large: None,
            file_meta: std::collections::BTreeMap::new(),
            galleries: std::collections::BTreeMap::new(),
            gallery_seq: 0,
            savings: Savings::new(&home),
            handed: AllHanded::new(&home),
            home: home.clone(),
            mock: None,
            ear,
            eye,
            screens,
            lacks: vec![],
            runtime,
            board,
            starting: Starting::default(),
            models: Models::default(),
            looking: Looking::default(),
            usage: Usage::default(),
            load: DeviceLoad::default(),
            keys: Keys::default(),
            panel: Panel::default(),
            html: HtmlView::new(ToApp {
                ear: html,
                of: Some(PageOf::Html),
            }),
            arriving: BTreeMap::new(),
            draft_generations: BTreeMap::new(),
            offers: Offers::default(),
            standing: Standing::Unpaired,
            shut_out: ShutOutStore::open(&home),
            pairing_attempt: 0,
            last_heard_ms: None,
            writing: Writing::default(),
            told_outbox: 0,
            has_synced: false,
            news: None,
            page,
            waiting: None,
            can_dismiss: false,
            copies,
            done,
            outside: Outside::default(),
            dirty: false,
            notifications: Notifications::default(),
            look: Look::of(Theme::System, true),
            sign_ins: SignIns::default(),
        };
        let outcomes = Outcomes {
            done: finished,
            happened,
            came,
        };
        (actor, outcomes)
    }

    fn tell(&self, said: Value) {
        (self.ear)(said.to_string());
    }

    fn tell_each(&self, all: impl IntoIterator<Item = Value>) {
        all.into_iter().for_each(|said| self.tell(said));
    }

    fn reply(&self, id: Option<u64>, answer: Result<Value, String>) {
        let Some(id) = id else {
            if let Err(error) = answer {
                self.tell(json!({"heard": "trouble", "text": error}));
            }
            return;
        };
        self.tell(answer_to(Some(id), answer));
    }

    fn own(&self) -> Option<DeviceId> {
        self.board.link.as_ref().map(|link| link.paired().device)
    }

    fn manages(&self) -> bool {
        let own = self.own();
        own.is_none_or(|own| !self.board.index.device(own).has_off(Scope::Manage))
    }

    fn tell_standing(&mut self) {
        self.told_outbox = self.board.waiting();
        let (standing, why) = match &self.standing {
            Standing::Unpaired => ("unpaired", None),
            Standing::Connecting => ("connecting", None),
            Standing::Online => ("online", None),
            Standing::Offline(why) => ("offline", Some(sentence(why))),
            Standing::Suspended => ("suspended", Some(how_to_resume(&self.board.gateway_name()))),
            Standing::Removed(why) => ("removed", Some(why.clone())),
            Standing::TooOld => (
                "too_old",
                Some("This app is too old for your gateway. Update it.".to_owned()),
            ),
        };
        let gateway = self
            .board
            .link
            .as_ref()
            .map(|link| link.paired().gateway_name.clone());
        let gateway_key = self
            .board
            .link
            .as_ref()
            .map(|link| link.paired().gateway_key.to_string());
        let address = self.board.link.as_ref().and_then(Link::address);
        self.tell(json!({
            "heard": "standing",
            "standing": standing,
            "shut_out": self.shut_out.get().map(ShutOut::as_str),
            "why": why,
            "gateway": gateway,
            "gateway_key": gateway_key,
            "address": address,
            "last_heard_ms": self.last_heard_ms,
            "outbox_waiting": self.told_outbox,
            "you": self.own(),
        }));
    }

    fn is_locked(&self) -> bool {
        self.lock.is_locked(Moment::now())
    }

    fn is_looked_at(&self) -> bool {
        self.you.is_in_front() && !self.is_locked()
    }

    fn tell_lock(&mut self) {
        let could_ask = self.board.link.is_some() && self.mock.is_none();
        let said = self.lock.news(Moment::now(), could_ask);
        self.tell_each(said);
    }

    fn unlock(&mut self) {
        self.lock.unlock();
        let waits = std::mem::take(&mut self.lock.waits);
        for asked in waits {
            if !self.shut_out.is_shut_out() || asked.ask.works_while_shut_out() {
                self.ask(asked);
            }
        }
        self.dirty = true;
        self.say_its_used();
        self.tell_lock();
        self.hand_over_saved();
    }

    fn is_disconnected(&self) -> bool {
        self.shut_out.is_shut_out()
            || matches!(
                self.standing,
                Standing::Offline(_) | Standing::Suspended | Standing::TooOld
            )
    }

    fn set_standing(&mut self, standing: Standing) {
        if self.standing != standing {
            let was_disconnected = self.is_disconnected();
            self.standing = standing;
            self.tell_standing();
            if was_disconnected != self.is_disconnected() && !self.looking.words().is_empty() {
                self.tell_found(self.looking.words());
            }
        }
    }

    fn tell_drafts(&mut self) {
        let said = self.writing.starts_over(&self.board);
        self.tell(said);
    }

    fn forgets_older_drafts(&self) {
        if self.mock.is_some() {
            return;
        }
        let _ = std::fs::remove_file(older_drafts::file(&self.home));
    }

    fn attach(&mut self, id: Option<u64>, of: Of, name: String, brings: Brings) {
        *self.arriving.entry(of.clone()).or_default() += 1;
        let generation = self.draft_generations.get(&of).copied().unwrap_or(0);
        let (keeper, done) = (self.board.drafts().keeper(), self.done.clone());
        self.runtime.spawn(async move {
            let keeps = meh_telemetry::blocking(move || keeper.keep(&name, brings, now_ms()));
            let kept = keeps.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = done.send(Done::Attached(id, of, generation, kept));
        });
    }

    fn put_back(&mut self, thread: ThreadId, words: &str) {
        self.board.puts_back(&Of::Thread(thread), words);
        self.tell(writing::back(&Of::Thread(thread), words));
    }

    fn answered(&mut self, answer: &Answer) {
        let thread = answer.thread;
        self.tell(json!({"heard": "answered", "thread": thread}));
        let id = self.outside.ended(answer.question);
        self.reply(id, Ok(Value::Null));
    }

    fn not_answered(&mut self, answer: &Answer, Problem { what, why, .. }: &Problem) {
        if let Some(words) = &answer.typed {
            self.tell(writing::back(&Of::Thread(answer.thread), words));
        }
        let id = self.outside.ended(answer.question);
        self.reply(id, Err(format!("{what}: {why}")));
    }

    fn wakes(&mut self) {
        if let Some(link) = &self.board.link {
            link.look_again();
            self.news.get_or_insert_with(|| link.follow());
        }
    }

    fn answer_from_outside(&mut self, answer: FromOutside) {
        if self.has_synced && self.news.is_some() {
            return self.send_from_outside(&answer, false);
        }
        self.wakes();
        self.put_back(answer.thread, &answer.text);
        self.outside.waits(answer);
    }

    fn send_answered_early(&mut self) {
        for answer in self.outside.waited() {
            let of = Of::Thread(answer.thread);
            match self.board.drafts().typed(&of, &answer.text) {
                None => self.reply(answer.id, Ok(Value::Null)),
                Some(_) => self.send_from_outside(&answer, true),
            }
        }
    }

    fn send_from_outside(&mut self, answer: &FromOutside, is_in_the_composer: bool) {
        let (thread, text) = (answer.thread, &answer.text);
        let sent = self
            .outside
            .sends(&mut self.board, answer, is_in_the_composer);
        match sent {
            Ok(()) if is_in_the_composer => {
                self.tell_each(writing::taken(&self.board, &Of::Thread(thread), text));
            }
            Ok(()) => {}
            Err(why) => {
                if !is_in_the_composer {
                    self.put_back(thread, text);
                }
                self.reply(answer.id, Err(why.into()));
            }
        }
    }

    fn happened(&mut self, happened: Happened) {
        for notice in self.board.happened(happened) {
            match notice {
                Notice::Problem(Problem { what, why, .. }) => {
                    self.tell(json!({"heard": "trouble", "text": format!("{what}: {why}")}));
                }
                Notice::Answered(answer) => self.answered(&answer),
                Notice::NotAnswered(answer, problem) => self.not_answered(&answer, &problem),
                Notice::NotSent(thread, _) if self.page.thread() == Some(thread) => {}
                Notice::NotSent(_, Problem { what, why, .. }) => {
                    self.tell(json!({"heard": "trouble", "text": format!("{what}. {why}")}));
                }
                Notice::SettingsAreBack => {}
                Notice::Opens(url) => self.tell(json!({"heard": "sign_in_page", "url": url})),
                Notice::Drawings(drawings) => {
                    let drawings = drawings.iter();
                    let drawings: BTreeMap<_, _> = drawings
                        .map(|(name, png)| (name, STANDARD.encode(png)))
                        .collect();
                    self.tell(json!({"heard": "drawings", "drawings": drawings}));
                }
            }
        }
        self.keep_up_with_skills();
        self.page.shows(&self.board);
    }

    async fn run(mut self, mut asks: UnboundedReceiver<Asked>, mut outcomes: Outcomes) {
        self.resume();
        self.tell_lock();
        self.tell_standing();
        if !self.shut_out.is_shut_out() {
            self.tell_drafts();
        }
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        let mut used = tokio::time::interval(A_MINUTE);
        used.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let locks = after(self.lock.locks_in(Moment::now()));
            let settles = after(self.you.says_in(Instant::now()));
            tokio::select! {
                asked = asks.recv() => match asked {
                    Some(asked) => self.ask(asked),
                    None => return,
                },
                Some(finished) = outcomes.done.recv() => self.finished(finished),
                Some(it) = outcomes.happened.recv() => self.happened(it),
                Some(told) = next(self.news.as_mut()) => self.told(told),
                (thread, heard) = self.screens.news() => match heard {
                    Ok(open) => self.has_open(thread, open),
                    Err(error) => {
                        self.screens.failed(&error);
                        self.dirty = true;
                    }
                },
                Some(it) = outcomes.came.recv() => self.page.came(it, &self.board),
                it = comes(self.large.as_mut()) => self.came_for_the_panel(it),
                _ = tick.tick(), if self.dirty => self.flush(),
                _ = used.tick(), if self.you.is_in_front() => self.a_minute_passes(),
                () = locks => {}
                () = settles => {}
            }
            self.settle();
        }
    }

    fn has_open(&mut self, thread: ThreadId, open: Vec<OnScreen>) {
        let refs = open.iter().map(OnScreen::which).collect();
        self.page.has_open(thread, refs);
        self.screens.glass().has_open(thread, &open);
        self.tell(json!({"heard": "glass"}));
        self.dirty = true;
        self.screens.are(thread, open);
        self.lacks = self.what_screens_lack();
        self.tell_screens();
    }

    fn open_screens(&self) -> Option<(ThreadId, &[OnScreen])> {
        let thread = self.screens.of()?;
        Some((thread, self.screens.on(thread)?))
    }

    fn what_screens_lack(&self) -> Vec<Option<String>> {
        let index = &self.board.index;
        let (thread, all) = self.open_screens().unzip();
        let lacks = |its: &OnScreen| index.what_a_screen_lacks(thread?, &its.by);
        all.into_iter().flatten().map(lacks).collect()
    }

    fn tell_screens(&self) {
        #[derive(serde::Serialize)]
        struct Shown<'a> {
            #[serde(flatten)]
            its: &'a OnScreen,
            #[serde(skip_serializing_if = "Option::is_none")]
            lacks: &'a Option<String>,
        }
        let Some((thread, all)) = self.open_screens() else {
            return;
        };
        let shown = all
            .iter()
            .zip(&self.lacks)
            .map(|(its, lacks)| Shown { its, lacks });
        let open: Vec<_> = shown.collect();
        self.tell(json!({"heard": "screens", "thread": thread, "open": open}));
    }

    fn follow_screens(&mut self) {
        let has_some = |thread: &ThreadId| {
            self.panel.lists() == Some(*thread)
                || self.screens.watched(*thread).next().is_some()
                || self.page.shows_a_screen()
        };
        let sees = self
            .page
            .thread()
            .filter(|_| self.is_looked_at())
            .filter(has_some);
        if sees != self.screens.of() {
            self.screens.follow(sees.zip(self.board.live()));
        }
    }

    fn use_screen(&self, which: Which, inputs: Option<(InTurn, Vec<Input>)>) {
        let (Some((in_turn, inputs)), Some(live)) = (inputs, self.board.live()) else {
            return;
        };
        let (thread, by, id) = which.clone();
        let about = meh_screens::viewer::asks_what_is_at(&inputs);
        let sent = live.uses(UseScreen {
            thread,
            by,
            id,
            inputs,
            in_turn: Some(in_turn),
        });
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let _ = done.send(Done::UsedScreen(which, in_turn, about, sent.await));
        });
    }

    fn settle(&mut self) {
        if let Some(said) = self.sign_ins.follows_the_browser(&self.board) {
            self.dirty = true;
            self.tell(said);
        }
        self.board
            .has_open(self.page.thread().into_iter().collect());
        self.says_where_you_are();
        self.dirty |= self.board.has_changed() || self.board.waiting() != self.told_outbox;
        self.follow_screens();
        let lacks = self.what_screens_lack();
        if self.lacks != lacks {
            self.lacks = lacks;
            self.tell_screens();
        }
        self.panel.follows(&self.board, self.is_looked_at());
        self.sync_html();
        self.tell_lock();
        let can_dismiss = self.page.has_something_open();
        if self.can_dismiss != can_dismiss {
            self.can_dismiss = can_dismiss;
            self.tell(json!({"heard": "can_dismiss", "on": can_dismiss}));
        }
        let Some(thread) = self.page.thread() else {
            self.waiting = None;
            return;
        };
        let waiting = waits(self.page.waiting(), self.page.is_shown());
        if self.waiting != Some((thread, waiting)) {
            self.waiting = Some((thread, waiting));
            self.tell(json!({"heard": "waiting", "thread": thread, "waiting": waiting}));
        }
    }

    fn says_where_you_are(&mut self) {
        let (open, is_looked_at) = (self.page.thread(), self.is_looked_at());
        let now = (Instant::now(), now_ms());
        if let Some(thread) = self.you.says(open, is_looked_at, now) {
            self.board.says(SayHere {
                thread: Some(thread),
            });
        }
    }

    fn finds_your_place(&mut self) {
        let Some(own) = self.own().filter(|_| self.is_looked_at()) else {
            return;
        };
        let (from, now) = (self.page.thread(), Instant::now());
        let went = self.you.finds_your_place(&self.board, own, from, now);
        self.tell_each(went);
    }

    fn flush(&mut self) {
        self.dirty = false;
        if self.shut_out.is_shut_out() {
            if self.board.waiting() != self.told_outbox {
                self.tell_standing();
            }
            return;
        }
        *self.words.lock().unwrap_or_else(PoisonError::into_inner) =
            Words::of(&self.board.index.state);
        if self.board.waiting() != self.told_outbox {
            self.tell_standing();
        }
        let Some(own) = self.own() else { return };
        self.sees_panel();
        self.read_open();
        self.board.has_changed();
        let is_looked_at = self.is_looked_at();
        self.notifications
            .follow(&self.board, is_looked_at, now_ms());
        let showing = sidebar::Showing {
            open: self.page.thread(),
            unsent: self.board.not_sent(),
            ..sidebar::Showing::default()
        };
        let disconnected = self.is_disconnected();
        let view = view::build(
            &self.board,
            &view::Context {
                own,
                showing: &showing,
                page_project: self.panel.project(),
                last_project: self.starting.project(),
                history: self.notifications.history(),
                in_browser: self.sign_ins.in_browser(),
                synced: self.has_synced,
                disconnected,
                last: self.you.last(),
            },
        );
        self.tell(view);
        let starting = self.starting.news(&self.board.index);
        let models = self.models.news(&self.board.index);
        for said in starting.into_iter().chain(models) {
            self.tell(said);
        }
        let usage = self.usage.news(&self.board.index, is_looked_at, now_ms());
        let load = self.load.news(&self.board, is_looked_at, now_ms());
        let key = self.keys.news(&self.board, is_looked_at, now_ms());
        self.tell_each([usage, load, key].into_iter().flatten());
        self.tell_panel();
        self.page.set_up(&self.board, around(self.look));
        self.page.shows(&self.board);
        if let Some(large) = &mut self.large {
            large.page.set_up(&self.board, around(self.look));
        }
        self.finds_your_place();
    }

    fn sees_panel(&mut self) {
        if !self.is_looked_at() {
            return;
        }
        let large = self.large.as_ref().and_then(|large| {
            let At { seq, index } = large.its.thing.as_block()?;
            Some((large.its.thread, Key::Block { seq, index }))
        });
        let watched = self.screens.all_watched().map(|(thread, by, id)| {
            let (by, id) = (by.clone(), id.clone());
            (*thread, Key::Screen { by, id })
        });
        for (thread, key) in watched.chain(large).collect::<Vec<_>>() {
            self.sees(thread, &key);
        }
    }

    fn sees(&mut self, thread: ThreadId, key: &Key) {
        self.dirty |= self.board.see(thread, key, None);
    }

    fn tell_whats_new(&mut self) {
        let thread = self.page.thread();
        let threads = &self.board.index.threads;
        let listed = thread.and_then(|thread| threads.get(&thread));
        let is_shut_out = matches!(self.standing, Standing::Removed(_) | Standing::Suspended);
        let on = listed
            .filter(|_| !is_shut_out)
            .and_then(|its| its.whats_new.as_ref())
            .is_some_and(|new| {
                let is_new = new.things().iter().any(|its| !is_only_for_a_computer(its));
                is_new || !new.screens().is_empty()
            });
        let said = json!({"heard": "something_new", "thread": thread, "on": on});
        if self.told_new.as_ref() != Some(&said) {
            self.tell(said.clone());
            self.told_new = Some(said);
        }
    }

    fn came_for_the_panel(&mut self, came: Came) {
        if let Some(large) = &mut self.large {
            large.page.came(came, &self.board);
        }
        self.dirty = true;
    }

    fn draws_once_its_slow(&self) {
        let done = self.done.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(SAYS_LOADING_AFTER).await;
            let _ = done.send(Done::Waited);
        });
    }

    fn open_thing(&mut self, opens: OpensThing) {
        let OpensThing { thread, thing } = opens.clone();
        let to = ToApp {
            ear: self.ear.clone(),
            of: Some(PageOf::Thing(thing.clone())),
        };
        let gates = {
            let fence = self.fence.lock().unwrap_or_else(PoisonError::into_inner);
            fence.gates()
        };
        let page = page(to, self.copies.clone(), gates);
        self.large = match thing {
            ShownId::Block(at) => {
                let known = (self.page.thread() == Some(thread))
                    .then(|| self.page.event_at(at.seq))
                    .flatten();
                Large::new(&self.board, opens, known, page)
            }
            ShownId::File(path) => {
                let (mime, size) = self.file_meta.get(&path).cloned().unwrap_or_else(|| {
                    let mime = files::viewed_kind(&path)
                        .map(|(_, mime)| mime)
                        .unwrap_or_else(|| "application/octet-stream".to_owned());
                    (mime, 0)
                });
                Large::new_file(&self.board, opens, path, mime, size, page)
            }
            ShownId::Gallery(id) => {
                let Some((items, at)) = self.galleries.get(&id).cloned() else {
                    return;
                };
                let known = if self.page.thread() == Some(thread) {
                    self.page.events_for_gallery(&items)
                } else {
                    vec![]
                };
                Large::new_gallery(&self.board, opens, items, at, known, page)
            }
        };
        if let Some(large) = &mut self.large {
            large.page.set_up(&self.board, around(self.look));
        }
        self.sees_panel();
        self.draws_once_its_slow();
        self.dirty = true;
    }

    fn why_no_panels(&self) -> Option<String> {
        match &self.standing {
            _ if !needs_a_newer_gateway(&self.board.index) => None,
            _ if self.board.cant_ask_for_views() => {
                Some(needs_a_newer_mehd(&self.board.gateway_name()))
            }
            Standing::Connecting | Standing::Online => None,
            _ => Some(self.board.nothing_new()),
        }
    }

    fn tell_panel(&mut self) {
        let why_none = self.why_no_panels();
        let (screens, why_no_screens) = match self.panel.lists() {
            Some(of) => (self.screens.on(of), self.screens.why_not(of)),
            None => (None, None),
        };
        let around = AroundList {
            board: &self.board,
            connected: self.has_synced && !self.is_disconnected(),
            why_none: why_none.as_deref(),
            screens,
            why_no_screens,
        };
        for said in self.panel.news(&around) {
            self.tell(said);
        }
        if let Some(said) = self.large.as_mut().and_then(Large::news) {
            self.tell(said);
        }
        self.tell_whats_new();
    }

    fn read_open(&mut self) {
        let is_looked_at = self.is_looked_at() && self.standing == Standing::Online;
        if let Some(thread) = self.you.reads(self.page.thread(), is_looked_at) {
            self.board.read(thread);
        }
    }

    fn a_minute_passes(&mut self) {
        self.say_its_used();
        let has_ages =
            self.board.index.threads.values().any(|listed| {
                listed.summary.archived.is_none() && listed.summary.last_active_ms > 0
            });
        self.dirty |= self.board.as_of().is_some() || self.panel.lists().is_some() || has_ages;
    }

    fn say_its_used(&self) {
        if self.is_looked_at() {
            self.board.says(SayHere::default());
        }
    }

    fn looks_again(&mut self) {
        self.usage.looks_again();
        self.load.looks_again();
        self.keys.looks_again();
        self.dirty = true;
    }

    fn resume(&mut self) {
        match (paired::with(&self.home), self.shut_out.get()) {
            (Some(_), Some(ShutOut::Removed)) => {
                self.standing = Standing::Removed("This device was removed.".into());
            }
            (Some(paired), Some(ShutOut::Blocked)) => {
                self.standing = Standing::Suspended;
                self.connect(paired);
            }
            (Some(paired), None) => {
                self.connect(paired);
            }
            (None, _) => {
                self.shut_out.set(None);
            }
        }
    }

    fn forget_gateway(&mut self) {
        self.leaves_its_gateway();
        self.forgets_older_drafts();
        self.board.forgets();
        let _ = std::fs::remove_file(self.home.join("folded.json"));
        self.you.forgets();
        if self.mock.is_none()
            && let Err(error) = reporting::forget(&self.home)
        {
            meh_telemetry::report!(error, "couldn't forget the diagnostics setting");
        }
        self.tell(json!({"heard": "left_gateway"}));
    }

    fn save(&self, paired: &Paired) {
        if self.mock.is_none() {
            paired::keeps(&self.home, paired);
        }
    }

    fn follow_diagnostics(&self) {
        if self.mock.is_some() {
            return;
        }
        let state = &self.board.index.state;
        state.apply_to_reports();
        if let Err(error) = reporting::save(&self.home, state) {
            meh_telemetry::report!(error, "couldn't save the diagnostics setting");
        }
    }

    fn leaves_its_gateway(&mut self) {
        self.news = None;
        self.last_heard_ms = None;
        self.told_outbox = 0;
        self.has_synced = false;
        self.page.close();
        self.starting = Starting::default();
        self.models = Models::default();
        self.looking = Looking::default();
        self.copies.forget();
        self.handed.forgets();
        self.you.leaves_its_gateway();
        self.sign_ins = SignIns::default();
        self.offers = Offers::default();
        self.notifications.forgets();
        (self.panel, self.large) = (Panel::default(), None);
        self.draft_generations
            .values_mut()
            .for_each(|generation| *generation += 1);
        self.told_new = None;
        self.savings.forgets();
        self.tell(self.savings.said());
        let locked = std::mem::take(&mut self.lock.waits).into_iter();
        let ids = locked.map(|it| it.id).chain(self.outside.leaves());
        for id in ids.filter(Option::is_some) {
            self.reply(id, Err(LEFT.into()));
        }
    }

    fn enter_mock(&mut self, id: Option<u64>, scenario: Option<String>, instant: bool) {
        let scenario = match scenario.as_deref() {
            Some(name) => match name.parse::<Scenario>() {
                Ok(scenario) => scenario,
                Err(_) => return self.reply(id, Err(format!("Unknown mock scenario: {name}"))),
            },
            None => Scenario::Typical,
        };
        let pacing = if instant {
            Pacing::Instant
        } else {
            Pacing::Interactive
        };
        let mock = Mock::new(scenario, pacing);
        self.leaves_its_gateway();
        self.shut_out = ShutOutStore::memory();
        self.lock.turns_into(Lock::memory());
        self.you.remembers(Last::default());
        self.board.swap_stores(Stores::memory());
        self.copies.moves_to(self.board.local());
        let link = mock.link(self.runtime.clone());
        self.news = Some(link.follow());
        self.board.connects(link);
        self.mock = Some(mock);
        self.set_standing(Standing::Connecting);
        self.tell_drafts();
        self.reply(id, Ok(Value::Null));
    }

    fn exit_mock(&mut self, id: Option<u64>) {
        self.mock = None;
        self.leaves_its_gateway();
        let stores = match paired::stores_in(&self.home) {
            Ok(stores) => stores,
            Err(error) => return self.reply(id, Err(error.to_string())),
        };
        self.board.swap_stores(stores);
        self.copies.moves_to(self.board.local());
        self.shut_out = ShutOutStore::open(&self.home);
        self.lock.turns_into(Lock::load(lock::file(&self.home)));
        self.you.remembers(Last::load(last::file(&self.home)));
        self.tell_drafts();
        self.set_standing(Standing::Unpaired);
        self.resume();
        self.reply(id, Ok(Value::Null));
    }

    fn connect(&mut self, paired: Paired) {
        self.news = None;
        self.page.close();
        self.has_synced = false;
        let key = match DeviceKey::load_or_create(&paired::key_file(&self.home)) {
            Ok(key) => key,
            Err(error) => return self.set_standing(Standing::Offline(error.to_string())),
        };
        match Link::new(paired, key, self.runtime.clone()) {
            Ok(link) => {
                self.news = Some(link.follow());
                self.board.connects(link);
                if !self.shut_out.is_shut_out() {
                    self.board.recalls();
                    self.dirty = true;
                    self.set_standing(Standing::Connecting);
                }
            }
            Err(error) => {
                if !self.shut_out.is_shut_out() {
                    self.set_standing(Standing::Offline(paired::words(&error)));
                }
            }
        }
    }

    fn told(&mut self, told: Told) {
        if !matches!(told, Told::Reached | Told::News(_)) {
            self.board.is_cut_off();
            self.dirty = true;
            self.sign_ins.is_cut_off();
        }
        match told {
            Told::Reached => {
                self.last_heard_ms = Some(now_ms());
                let was_shut_out = self.shut_out.is_shut_out();
                if was_shut_out {
                    self.shut_out.set(None);
                    self.pairing_attempt += 1;
                    if !self.board.knows_a_list() {
                        self.board.recalls();
                    }
                    self.tell_drafts();
                }
                self.board.reaches();
                if let Standing::Connecting | Standing::Offline(_) | Standing::Suspended =
                    self.standing
                {
                    let next = match self.board.knows_a_list() {
                        true => Standing::Online,
                        false => Standing::Connecting,
                    };
                    if self.standing == next && was_shut_out {
                        self.tell_standing();
                    } else {
                        self.set_standing(next);
                    }
                } else if was_shut_out {
                    self.tell_standing();
                }
                self.dirty = true;
            }
            Told::News(news) => {
                self.last_heard_ms = Some(now_ms());
                match &news {
                    News::All { .. } => {
                        let was_shut_out = self.shut_out.is_shut_out();
                        if was_shut_out {
                            self.shut_out.set(None);
                            self.pairing_attempt += 1;
                            self.tell_drafts();
                        }
                        self.has_synced = true;
                        self.you.has_a_fresh_list();
                        if self.standing == Standing::Online && was_shut_out {
                            self.tell_standing();
                        } else {
                            self.set_standing(Standing::Online);
                        }
                    }
                    News::Alert { .. } | News::SignInAlert { .. } => {
                        if self.dirty || self.board.has_changed() {
                            self.flush();
                        }
                        if let Some(said) = notifications::alert(&self.board.index, &news) {
                            self.tell(said);
                        }
                    }
                    _ => {}
                }
                let learns = matches!(news, News::All { .. } | News::State { .. });
                let is_back = matches!(news, News::All { .. });
                self.board.hears(news);
                let sign_in = self.sign_ins.follow(&self.board.index);
                self.tell_each(sign_in);
                self.keep_up_with_skills();
                if learns {
                    self.follow_diagnostics();
                }
                if is_back {
                    self.notifications.is_back(&self.board);
                    self.copies.is_back();
                    self.panel.tries_pictures_again();
                    self.send_answered_early();
                    if let Some(to) = self.sign_ins.waited() {
                        self.sign_in(to);
                    }
                }
                if let Some(link) = &self.board.link {
                    self.copies.keep_up(link, &self.board.index);
                }
                if learns
                    && let Some(link) = &self.board.link
                    && let Some(addresses) = link.learn(&self.board.index.state)
                {
                    let mut paired = link.paired().clone();
                    paired.addresses = addresses;
                    self.save(&paired);
                }
                self.dirty = true;
            }
            Told::Offline(why) => self.set_standing(Standing::Offline(why)),
            Told::Refused(why) => {
                let was_removed = self.shut_out.is_removed();
                self.shut_out.set(Some(ShutOut::Removed));
                self.board.was_refused();
                let next = Standing::Removed(why);
                if self.standing == next && !was_removed {
                    self.tell_standing();
                } else {
                    self.set_standing(next);
                }
            }
            Told::Suspended => {
                let was_blocked = self.shut_out.is_blocked();
                self.shut_out.set(Some(ShutOut::Blocked));
                if self.standing == Standing::Suspended && !was_blocked {
                    self.tell_standing();
                } else {
                    self.set_standing(Standing::Suspended);
                }
            }
            Told::TooOld => self.set_standing(Standing::TooOld),
            Told::Moved(paired) => {
                self.save(&paired);
                self.connect(*paired);
            }
        }
    }

    fn finished(&mut self, done: Done) {
        match done {
            Done::UsedScreen(which, in_turn, about, answer) => {
                if let Err(error) = &answer {
                    tracing::warn!("couldn't use a screen: {error}");
                }
                let more = self.screens.arrived(&which, in_turn, answer.is_ok());
                self.use_screen(which.clone(), more);
                match (answer, about) {
                    (Ok(said), Some(at)) => {
                        let unsaid = self.board.drafts().text(&Of::note(which.0));
                        let said = said.map(Said::pointed);
                        self.screens.glass().found(&which, at, said, unsaid);
                        self.tell(json!({"heard": "glass"}));
                    }
                    (Ok(Some(text)), None) => {
                        self.tell(json!({"heard": "copy", "text": text.words()}));
                    }
                    _ => {}
                }
            }
            Done::Attached(id, of, generation, kept) => {
                self.arriving.retain(|its, left| {
                    *left -= usize::from(its == &of);
                    *left > 0
                });
                let current = self.draft_generations.get(&of).copied().unwrap_or(0);
                if generation != current {
                    if let Ok(file) = kept {
                        file.discard();
                    }
                    self.reply(id, Ok(Value::Null));
                    return;
                }
                let kept = kept.map(|file| {
                    self.board.attaches(&of, file);
                    if !self.shut_out.is_shut_out() {
                        self.tell(writing::attached(&self.board, &of));
                    }
                    Value::Null
                });
                self.reply(id, kept);
            }
            Done::Paired(attempt, Ok(paired), id) => {
                let (paired, key) = *paired;
                if attempt != self.pairing_attempt {
                    self.runtime.spawn(async move {
                        let _ = forget_this_app(paired, key).await;
                    });
                    return self.reply(id, Err("Pairing was cancelled".into()));
                }
                let same_gateway =
                    paired::kept_in(&self.home).is_some_and(|was| was.is_same_gateway(&paired));
                if let Err(error) = key.replace(&paired::key_file(&self.home)) {
                    return self.reply(id, Err(format!("Couldn't keep this phone's key: {error}")));
                }
                if !same_gateway {
                    self.forget_gateway();
                }
                self.save(&paired);
                self.shut_out.set(None);
                self.told_new = None;
                self.starting = Starting::default();
                self.models = Models::default();
                if same_gateway
                    && older_drafts::file(&self.home).exists()
                    && let Ok(stores) = paired::stores_in(&self.home)
                {
                    self.board.swap_stores(stores);
                    self.copies.moves_to(self.board.local());
                }
                self.connect(paired.clone());
                self.tell_drafts();
                self.tell_standing();
                self.reply(id, Ok(json!({"gateway": paired.gateway_name})));
            }
            Done::Paired(attempt, Err(error), id) => {
                if attempt == self.pairing_attempt {
                    self.reply(id, Err(error));
                } else {
                    self.reply(id, Err("Pairing was cancelled".into()));
                }
            }
            Done::Titles(typed, Ok(found)) => {
                if self.looking.words() == typed.trim() {
                    self.looking.found_titles(found);
                    self.tell_found(&typed);
                }
            }
            Done::Titles(_, Err(error)) => {
                tracing::warn!("exception.message" = %error, "the gateway didn't search titles");
            }
            Done::AgentSignInBegan(profile, began) => {
                let said = self.sign_ins.began(&mut self.board, profile, began);
                self.tell_each(said);
            }
            Done::CodeSent(profile, id, sent) => {
                if !matches!(sent, Some(Ok(_))) {
                    let state = &self.board.index.state;
                    let said = self.sign_ins.couldnt_send(state, profile);
                    self.tell_each(said);
                }
                let sent = match sent {
                    Some(sent) => sent.map(|_| Value::Null).map_err(|why| why.words()),
                    None => Err(ISNT_OPEN.to_owned()),
                };
                self.reply(id, sent);
            }
            Done::DoorOpened(id, profile, Ok(door)) => {
                self.starts_chatgpt_sign_in(id, profile, door)
            }
            Done::DoorOpened(id, _, Err(why)) => self.reply(id, Err(why)),
            Done::Opened(thread, Ok(opened)) => self.opened(thread, opened),
            Done::Opened(_, Err(why)) => self.reply(None, Err(why)),
            Done::Clicked(thread, ended) => self.clicked(thread, ended),
            Done::HtmlActionEnded(request, thread, told, ended) => {
                let is_told = self.html.finish_action(request, &told, ended.as_ref());
                self.clicked(thread, ended.filter(|its| !is_told || its.is_ok()));
            }
            Done::HtmlDetailsRead(request, details) => {
                self.html.settle(request, details);
            }
            Done::PictureFailed(thread, path) => self.panel.picture_failed(thread, path),
            Done::Waited => self.dirty = true,
            Done::KeptBlock(Ok(path)) => {
                self.savings.is_ready(&path);
                self.hand_over_saved();
            }
            Done::KeptBlock(Err(why)) => self.reply(None, Err(why)),
            Done::Went(saving, went) => {
                if let Some((name, error)) = self.savings.went(saving, went) {
                    self.reply(None, Err(format!("Couldn't save {name}: {error}")));
                }
                self.tell(self.savings.said());
                self.hand_over_saved();
            }
            Done::Forgot(id) => {
                self.pairing_attempt += 1;
                self.shut_out.set(None);
                self.forget_gateway();
                self.lock.forget();
                self.tell_drafts();
                paired::forgets(&self.home);
                self.set_standing(Standing::Unpaired);
                self.reply(id, Ok(Value::Null));
            }
        }
    }

    fn sign_in(&mut self, to: SignInTo) {
        if !self.has_synced {
            self.sign_ins.waits_for_the_list(to);
            return;
        }
        if !self.manages() {
            return self.says_trouble(DOESNT_MANAGE);
        }
        match sign_ins::goes(&self.board.index, to) {
            None => {}
            Some(Goes::Asks { profile, device }) => self.asks_to_sign_in(profile, device, None),
            Some(Goes::ToItsPage(connector)) => {
                let page = self.sign_ins.opens_its_page(&mut self.board, connector);
                self.tell_each(page);
                self.dirty = true;
            }
        }
    }

    fn asks_to_sign_in(
        &self,
        profile: ProfileId,
        device: Option<DeviceId>,
        habitat: Option<HabitatKind>,
    ) {
        if !self.manages() {
            return self.says_trouble(DOESNT_MANAGE);
        }
        let Some(looks) = sign_ins::looks_where_its_set_up(&self.board, profile, device) else {
            let index = &self.board.index;
            return self.tell(sign_ins::on_the_sheet(index, profile, device, habitat));
        };
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let why = looks
                .await
                .unwrap_or_else(|error| Some(paired::words(&error)));
            if let Some(why) = why {
                ear(json!({"heard": "trouble", "text": why}).to_string());
            }
        });
    }

    fn starts_chatgpt_sign_in(&mut self, id: Option<u64>, profile: Option<ProfileId>, door: Door) {
        let (hears_reply, hears) = (self.ear.clone(), self.ear.clone());
        let replies = move |said| hears_reply(answer_to(id, said).to_string());
        let tells = move |said: Value| hears(said.to_string());
        let goes = sign_ins::to_chatgpt(&mut self.board, profile, door, replies, tells);
        self.runtime.spawn(goes);
    }

    fn keep_up_with_skills(&mut self) {
        if let Some(there) = self.offers.keeps_up(&self.board) {
            self.offers.knows(there);
            self.tell(json!({"heard": "skills"}));
        }
    }

    fn asking<T, F>(&self, id: Option<u64>, asks: impl FnOnce(Link) -> F)
    where
        T: serde::Serialize + Send + 'static,
        F: Future<Output = Result<T, ClientError>> + Send + 'static,
    {
        let Some(link) = self.board.link.clone() else {
            return self.reply(id, Err(ISNT_PAIRED.into()));
        };
        let asked = asks(link);
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let said = match asked.await {
                Ok(value) => json!({"heard": "reply", "id": id, "ok": value}),
                Err(error) => json!({"heard": "reply", "id": id, "error": paired::words(&error)}),
            };
            if id.is_some() || said.get("error").is_some() {
                ear(said.to_string());
            }
        });
    }

    fn acts<A: Act>(
        &mut self,
        id: Option<u64>,
        act: A,
        says: impl FnOnce(&A::Answer) -> Value + Send + 'static,
    ) {
        let doing = self.board.does(act);
        let Some(id) = id else { return };
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let ended = doing.ended().await;
            doing.is_heard();
            let said = match ended {
                Some(Ok(answer)) => Ok(says(&answer)),
                Some(Err(why)) => Err(why.words()),
                None => Err(LEFT.to_owned()),
            };
            ear(answer_to(Some(id), said).to_string());
        });
    }

    fn acts_unless<A: Act>(
        &mut self,
        id: Option<u64>,
        act: Result<A, String>,
        says: impl FnOnce(&A::Answer) -> Value + Send + 'static,
    ) {
        match act {
            Ok(act) => self.acts(id, act, says),
            Err(why) => self.reply(id, Err(why)),
        }
    }

    fn adds(&mut self, id: Option<u64>, adds: Result<AddProfile, String>) {
        self.acts_unless(id, adds, |profile| json!({"profile": profile}));
    }

    fn does_then<A: Act>(
        &mut self,
        act: A,
        then: impl FnOnce(Option<Ended<A::Answer>>) -> Done + Send + 'static,
    ) {
        let (doing, done) = (self.board.does(act), self.done.clone());
        self.runtime.spawn(async move {
            let ended = doing.ended().await;
            doing.is_heard();
            let _ = done.send(then(ended));
        });
    }

    fn ask(&mut self, Asked { id, ask }: Asked) {
        if self.is_locked() {
            match ask.while_locked() {
                WhileLocked::Works => {}
                WhileLocked::Waits => return self.lock.waits.push(Asked { id, ask }),
                WhileLocked::IsRefused if id.is_none() => return,
                WhileLocked::IsRefused => return self.reply(id, Err("meh is locked".into())),
            }
        }
        if self.shut_out.is_shut_out() && !ask.works_while_shut_out() {
            if id.is_some() {
                self.reply(id, Err("This device is blocked".into()));
            }
            return;
        }
        if self.board.link.is_none() && !ask.works_without_a_gateway() {
            return self.reply(id, Err(ISNT_PAIRED.into()));
        }
        match ask {
            Ask::Lock => self.lock.lock(),
            Ask::Unlock => self.unlock(),
            Ask::ChooseLock { on } => {
                let chosen = self.lock.choose(on);
                self.tell_lock();
                let chosen = chosen.map_err(|error| format!("Couldn't keep that: {error}"));
                return self.reply(id, chosen.map(|()| Value::Null));
            }
            Ask::Mock { scenario, instant } => return self.enter_mock(id, scenario, instant),
            Ask::Pair {
                link,
                code,
                name,
                model,
            } => return self.pair(id, &link, &code, name_to_pair_with(name, &model)),
            Ask::CancelPair => {
                self.pairing_attempt += 1;
                return self.reply(id, Ok(Value::Null));
            }
            Ask::Theme { theme, dark } => {
                self.look = Look::of(theme, dark);
                self.dirty = true;
            }
            Ask::PageSaid {
                said,
                of,
                attaching_new,
            } => {
                return match of {
                    Some(PageOf::Thing(thing)) => self.panels_page_said(thing, said),
                    Some(PageOf::Html) => self.handle_html_message(&said, attaching_new),
                    None => self.page_said(said),
                };
            }
            Ask::PageCrashed { of } => match of {
                None => {
                    self.page.crashed();
                    self.tell(json!({"heard": "queues", "on": false}));
                }
                Some(PageOf::Html) => {
                    self.html.crashed();
                    self.dirty = true;
                }
                Some(PageOf::Thing(thing)) => {
                    if let Some(large) = self.large.as_mut().filter(|large| large.is(&thing)) {
                        large.page.crashed();
                        self.dirty = true;
                    }
                }
            },
            Ask::Draft { key, text, set } => {
                let of = Of::keyed(&key).filter(|_| set == self.writing.set());
                if let Some(of) = of {
                    let is_new = self.board.drafts().text(&of) != text;
                    if let Of::Thread(thread) = of
                        && is_new
                    {
                        self.you.is_written_in(thread);
                    }
                    let needed = of == Of::New && self.board.drafts().needs_project();
                    self.board.types(&of, &text);
                    if needed && !self.board.drafts().needs_project() {
                        self.dirty = true;
                    }
                }
            }
            Ask::Attach { path, set, .. } if set != self.writing.set() => {
                let _ = std::fs::remove_file(path);
            }
            Ask::Attach {
                key, name, path, ..
            } => {
                return match Of::keyed(&key) {
                    Some(of) => self.attach(id, of, name, Brings::File(path)),
                    None => self.reply(id, Err("That thread isn't there any more".into())),
                };
            }
            Ask::Detach { key, file } => {
                if let Some(of) = Of::keyed(&key) {
                    self.board.detaches(&of, file);
                    self.tell(writing::attached(&self.board, &of));
                }
            }
            Ask::InFront => {
                if self.you.comes_to_front(now_ms()) {
                    self.news = None;
                }
                self.wakes();
                self.dirty = true;
                self.lock.is_back(Moment::now());
                self.tell_lock();
                self.looks_again();
                self.say_its_used();
            }
            Ask::InBack => {
                self.board.drafts().flush();
                let (index, open) = (&self.board.index, self.page.thread());
                self.you
                    .goes_to_back(index, open, self.mock.is_none(), now_ms());
                self.lock.leaves(Moment::now());
                self.screens.looks_away();
            }
            Ask::MayNotify { on } => self.notifications.may_ring(&self.board, on),
            Ask::RegisterPush { push } => self.notifications.registers(&self.board, push),
            Ask::FallsAsleep => {
                if self.you.falls_asleep() {
                    self.news = None;
                    self.board.local().flush();
                }
            }
            Ask::LookAgain => {
                self.wakes();
                self.board.send_what_waits();
            }
            Ask::Zone { name, is_24_hour } => {
                if let Some(on) = is_24_hour {
                    words::use_24_hour(on);
                    self.dirty = true;
                }
                match TimeZone::get(&name) {
                    Ok(zone) => words::use_zone(zone),
                    Err(error) => return self.reply(id, Err(error.to_string())),
                }
                self.dirty = true;
            }
            Ask::Covered { on } => {
                self.you.covers(on);
                self.dirty = true;
            }
            Ask::Chose { thread } => self.you.chooses(thread, now_ms()),
            Ask::Leaving => {
                self.board.finish_keeping();
                let ear = self.ear.clone();
                meh_telemetry::blocking(move || {
                    meh_telemetry::leaving();
                    ear(answer_to(id, Ok(Value::Null)).to_string());
                });
                return;
            }
            Ask::Forget => return self.forgets(id),
            Ask::Open { thread } => {
                self.you.opens(thread, self.page.thread(), now_ms());
                self.page.open(&self.board, thread, None);
                self.waiting = None;
                self.dirty = true;
            }
            Ask::Close => {
                self.you.closes(self.page.thread(), now_ms());
                self.page.close();
                self.dirty = true;
            }
            Ask::OpenLink { url } => self.open_link(&url),
            Ask::CopyMessage => self.page.copy_message(),
            Ask::Dismiss => self.page.dismiss(),
            Ask::Say {
                thread,
                text,
                files,
            } => return self.say(id, thread, &text, &files),
            Ask::Start {
                project,
                text,
                files,
            } => return self.start(id, project, &text, &files),
            Ask::Tell { thread, command } => self.does(thread, command),
            Ask::Compose { project } => {
                if self.board.drafts().needs_project() {
                    self.starting.choose_project();
                } else {
                    match project {
                        Some(project) => self.starting.go_to(&self.board.index, project),
                        None => self.starting.choose_project(),
                    }
                }
                self.dirty = true;
            }
            Ask::Continue { thread } => {
                if let Some(its) = self.board.continues(thread) {
                    self.fills_in(its);
                }
            }
            Ask::Pick { pick } => {
                if matches!(pick, crate::menu::Pick::Project { .. }) {
                    self.board.clear_needs_project();
                }
                self.starting.pick(&self.board.index, pick);
                self.dirty = true;
            }
            Ask::FindChoices {
                thread,
                list,
                typed,
            } => {
                let index = &self.board.index;
                let found = match thread {
                    Some(thread) => models::find(index, thread, &list, &typed),
                    None => self.starting.find(index, &list, &typed),
                };
                return self.reply(id, Ok(json!(found)));
            }
            Ask::Answer {
                thread,
                question,
                text,
            } => {
                return self.answer_from_outside(FromOutside {
                    id,
                    thread,
                    question,
                    text,
                });
            }
            Ask::Served { path, of } => return self.serves(id, of, &path),
            Ask::Frame { path, of } => return self.frame(id, of, &path),
            Ask::Jump { typed } => self.jump(typed),
            Ask::Skills {
                thread,
                project,
                text,
                cursor,
            } => {
                let new = |project| {
                    let start = self.starting.in_project(&self.board.index, project);
                    start.whose_skills(project)
                };
                let thread = thread.map(|thread| Whose::Thread { thread });
                let of = thread.or_else(|| project.and_then(new));
                let menu = skills::read(&mut self.offers, &self.board, of, &text, cursor);
                return self.reply(id, Ok(menu));
            }
            Ask::ReviewSkill { skill } => {
                return self.asking(id, |link| {
                    let asked = link.ask(skill.reads());
                    async move { Ok(skills::review(&skill, &asked.await?)) }
                });
            }
            Ask::TurnSkillOn { skill, sum } => {
                return self.acts(id, skill.turns_on(sum), |_| Value::Null);
            }
            Ask::LeaveSkillOff { skill } => {
                return self.acts(id, skill.turns_off(), |_| Value::Null);
            }
            Ask::Usage { by, on } => {
                self.usage.is_shown(&self.board, by, on);
                self.dirty = true;
            }
            Ask::DeviceLoad { device } => {
                self.load.looks_at(&self.board, device);
                self.dirty = true;
            }
            Ask::LookAtKey { key } => {
                self.keys.looks_at(&self.board, key);
                self.dirty = true;
            }
            Ask::TurnKeyAgent(turn) => {
                let asks = keys::turns(&mut self.board, turn);
                return self.reply(id, Ok(asks.unwrap_or(Value::Null)));
            }
            Ask::TurnKeyModels { key, models, on } => {
                self.board.change(Change::KeyModels { key, models, on })
            }
            Ask::SetWord { word, on } => {
                return self.change_words(id, SetWord { word, on });
            }
            Ask::SetHeardAs { word, heard, on } => {
                return self.change_words(id, SetHeardAs { word, heard, on });
            }
            Ask::SeeNotifications => self.board.see_notifications(),
            Ask::SignIn { to } => {
                if let Some(to) = sign_ins::named(&to) {
                    self.sign_in(to);
                }
            }
            Ask::StopSignIn => {
                self.sign_ins.stops(&mut self.board);
                self.dirty = true;
            }
            Ask::PutOff { key } => {
                let own = self.own();
                let whats = own.map(|own| todos::whats(&self.board.index, own, &key));
                for what in whats.unwrap_or_default() {
                    self.board.put_off(what);
                }
            }
            Ask::ReadNotifications { ids } => self.notifications.reads(&mut self.board, ids),
            Ask::ClearNotifications { ids } => self.board.clear_notifications(ids),
            Ask::TurnSecurity { entry } => {
                self.notifications.turns(&mut self.board, entry);
                self.dirty = true;
            }
            Ask::History { on, security } => {
                self.notifications.shows(on, security);
                self.dirty = true;
            }
            Ask::OlderHistory => {
                self.notifications.reaches_back();
                self.dirty = true;
            }
            Ask::RenameProfile { profile, name } => {
                self.board.change(RenameProfile { profile, name })
            }
            Ask::GroupProfile { profile, group } => {
                self.board.change(GroupProfile { profile, group })
            }
            Ask::RemoveProfile { profile } => self.board.change(RemoveProfile { profile }),
            Ask::GetAccounts { device } => {
                let device_name = view::device_name(&self.board.index, device);
                let state = self.board.index.state.clone();
                return self.asking(id, |link| {
                    let asked = link.ask(GetAccounts { device });
                    async move {
                        let found = profiles::found_accounts(&state, asked.await?, &device_name);
                        Ok(json!({"accounts": found}))
                    }
                });
            }
            Ask::InstallAgent { device, harness } => {
                let asked = profiles::agent(&harness).map(|harness| InstallAgent {
                    device,
                    harness,
                    again: false,
                });
                return self.acts_unless(id, asked, |_| Value::Null);
            }
            Ask::CheckAgent { harness } => {
                let asked = profiles::agent(&harness).map(|agent| CheckAgent { agent });
                return self.acts_unless(id, asked, |_| Value::Null);
            }
            Ask::UpdateAgent { harness } => {
                let asked = profiles::agent(&harness).map(|agent| UpdateAgent { agent });
                return self.acts_unless(id, asked, |_| Value::Null);
            }
            Ask::AddFoundProfile(found) => return self.adds(id, found.adds()),
            Ask::AddKeyProfile(its) => return self.adds(id, its.adds()),
            Ask::AddProviderProfile(its) => return self.adds(id, its.adds()),
            Ask::AddCloudProfile(its) => return self.adds(id, Ok(its.adds())),
            Ask::StartAgentSignIn(to) => {
                let asked = match to.asks(&self.board.index) {
                    Ok(asked) => asked,
                    Err(why) => return self.reply(id, Err(why)),
                };
                let profile = asked.profile;
                let said = self.sign_ins.starts(&self.board.index.state, &asked);
                self.tell_each(said);
                self.does_then(asked, move |began| Done::AgentSignInBegan(profile, began));
            }
            Ask::SendAgentSignInCode { code } => {
                let Some(sends) = self.sign_ins.sends(code) else {
                    return self.reply(id, Err(ISNT_OPEN.into()));
                };
                let profile = sends.profile;
                self.does_then(sends, move |sent| Done::CodeSent(profile, id, sent));
                let said = self.sign_ins.said(&self.board.index.state);
                return self.tell_each(said);
            }
            Ask::EndAgentSignIn => self.sign_ins.ends(&mut self.board),
            Ask::StartChatGptSignIn { profile } => {
                let done = self.done.clone();
                self.runtime.spawn(async move {
                    let door = Door::open().await.map_err(|error| error.to_string());
                    let _ = done.send(Done::DoorOpened(id, profile, door));
                });
                return;
            }
            Ask::FinishChatGptSignIn(back) => {
                return self.acts(id, back.finishes(), |profile| json!({"profile": profile}));
            }
            Ask::Look(now) => {
                if now.again {
                    self.html.retry();
                }
                let before = self.panel.project();
                self.panel.looks_at(now);
                self.panel.follows(&self.board, self.is_looked_at());
                self.dirty |= self.panel.project() != before;
                self.tell_panel();
            }
            Ask::LookAway => {
                let before = self.panel.project();
                self.panel.looks_away();
                self.dirty |= self.panel.project() != before;
            }
            Ask::List(now) => {
                if self.panel.lists() != Some(now.thread) {
                    self.draws_once_its_slow();
                }
                self.panel.overview.lists(now);
                self.panel.follows(&self.board, self.is_looked_at());
                self.dirty = true;
            }
            Ask::ListAway => self.panel.overview.leaves(),
            Ask::OpenThing(opens) => self.open_thing(opens),
            Ask::CloseThing => self.large = None,
            Ask::OpenPage { thread, url } => {
                self.open_link(&url);
                self.sees(thread, &Key::Page(url));
            }
            Ask::Click(click) => return self.clicks(id, click),
            Ask::AnswerHtmlConfirmation { number, yes } => {
                if let Some(confirmed) = self.html.answer_confirmation(number, yes) {
                    match confirmed {
                        Confirmed::Action { request, clicks } => {
                            self.run_html_action(request, *clicks);
                        }
                        Confirmed::Prompt {
                            text,
                            project,
                            source,
                        } => self.apply_prompt_from_html(text, project, source),
                    }
                }
            }
            Ask::Picture { thread, path } => return self.picture(id, Linked { thread, path }),
            Ask::SaveFile { thread, path } => {
                let started = self.saves(Linked { thread, path });
                return self.reply(id, started.map(|()| Value::Null));
            }
            Ask::SaveThing(its) => match its.thing {
                ShownId::Block(at) => {
                    self.save_block(
                        Some(ShownId::Block(at)),
                        BlockRef {
                            seq: at.seq,
                            index: at.index,
                        },
                    );
                }
                ShownId::File(path) => {
                    let started = self.saves(Linked {
                        thread: its.thread,
                        path,
                    });
                    return self.reply(id, started.map(|()| Value::Null));
                }
                ShownId::Gallery(_) => {}
            },
            Ask::StopSaving { saving } => {
                self.savings.stops(saving);
                self.tell(self.savings.said());
            }
            Ask::Watch {
                watching,
                thread,
                screen: ScreenRef { by, id: its },
                takes_video,
            } => {
                let eye = self.eye.clone();
                let screen = FollowScreen {
                    thread,
                    by,
                    id: its,
                    takes_video,
                    takes_agent: true,
                    watch: None,
                };
                let Some(live) = self.board.live() else {
                    return;
                };
                let ear = self.ear.clone();
                let redraws = move || ear(json!({"heard": "glass"}).to_string());
                self.screens
                    .watch(&self.runtime, &live, watching, screen, eye, redraws);
                self.sees_panel();
            }
            Ask::Unwatch { watching } => self.screens.unwatch(watching),
            Ask::UseScreen {
                thread,
                screen: ScreenRef { by, id: its },
                inputs,
            } => {
                let which = (thread, by, its);
                let inputs = self.screens.uses(&which, inputs);
                self.use_screen(which, inputs);
            }
            Ask::WhatIs {
                thread,
                screen: ScreenRef { by, id: its },
                x,
                y,
            } => {
                let which = (thread, by, its);
                let inputs = self.screens.asks_about(&which, (x, y));
                self.use_screen(which, inputs);
            }
            Ask::WriteNote { thread, text } => {
                self.board.types(&Of::note(thread), &text);
            }
            Ask::SendNote { thread, text } => return self.send_note(id, thread, &text),
        }
        self.reply(id, Ok(Value::Null));
    }

    fn change_words<E>(&mut self, id: Option<u64>, asked: E)
    where
        E: meh_link::shared::setting::Setting + Into<meh_client::settings::Wanted>,
    {
        if !self.manages() {
            return self.reply(
                id,
                Err("That's turned off for this device. Turn it on in the desktop app, under Settings, then Devices.".into()),
            );
        }
        let mut state = self.board.index.state.clone();
        if let Err(error) = state.show(&asked, now_ms()) {
            return self.reply(id, Err(sentence(&error.to_string())));
        }
        self.board.change(asked);
        self.reply(id, Ok(Value::Null));
    }

    fn forgets(&mut self, id: Option<u64>) {
        if self.mock.is_some() {
            return self.exit_mock(id);
        }
        let Some(link) = &self.board.link else {
            return self.reply(id, Err(ISNT_PAIRED.into()));
        };
        let (paired, done) = (link.paired().clone(), self.done.clone());
        let key = DeviceKey::load_or_create(&paired::key_file(&self.home));
        self.runtime.spawn(async move {
            if let Ok(key) = key {
                let gone =
                    tokio::time::timeout(Duration::from_secs(5), forget_this_app(paired, key));
                let _ = gone.await;
            }
            let _ = done.send(Done::Forgot(id));
        });
    }

    fn picture(&self, id: Option<u64>, linked: Linked) {
        let (turns, done) = (self.panel.takes_turns(), self.done.clone());
        let handed = self.handed.to_a_panel.clone();
        self.asking(id, |link| async move {
            let _turn = turns.acquire_owned().await;
            let whole = files::whole(&link, linked.clone()).await;
            if whole.is_err() {
                let _ = done.send(Done::PictureFailed(linked.thread, linked.path));
            }
            let bytes = whole?;
            let picture = meh_telemetry::blocking(move || handed.over(&bytes)).await;
            let picture = picture.map_err(io::Error::other).flatten();
            let picture = picture.map_err(|it| ClientError::GaveUp(it.to_string()))?;
            Ok(json!({"picture": picture}))
        });
    }

    fn sync_html(&mut self) {
        if let Some((at, why)) = self.panel.failed_html_step() {
            self.html.open_failed(at.as_ref(), &sentence(&why));
        }
        if self.board.link.is_none() || self.board.has_lost_its_gateway() {
            self.html.refresh_failed(GATEWAY_IS_AWAY);
        } else if let Some(why) = self.panel.failed_html_refresh() {
            self.html.refresh_failed(&sentence(&why));
        }
        let visible = self.panel.visible_page();
        let closed = self.html.sync(visible, &self.board, &self.look);
        self.panel.html_problem = self.html.problem();
        self.tell_each(closed);
    }

    fn handle_html_message(&mut self, message: &Value, attaching_new: bool) {
        let action = self.html.handle_message(message);
        self.dirty |= self.html.problem().is_some();
        match action {
            None | Some(PageAction::Loaded) => {}
            Some(PageAction::OpenStep { at, replace }) => {
                self.panel.open_html_step(&self.board, at, replace);
                self.dirty = true;
            }
            Some(PageAction::OpenThread(thread)) => self.open_thread_from_html(thread),
            Some(PageAction::OpenLink(url)) => match meh_client::read_link(&url) {
                Some(thread) => self.open_thread_from_html(thread),
                None => self.open_link(&url),
            },
            Some(PageAction::Copy(text)) => {
                self.tell(json!({"heard": "copy", "text": text}));
            }
            Some(PageAction::Refresh) => {
                if self.board.link.is_none() || self.board.has_lost_its_gateway() {
                    self.html.refresh_failed(GATEWAY_IS_AWAY);
                } else if self.panel.refresh_html() {
                    self.dirty = true;
                } else {
                    self.html.refresh_failed(PAGE_IS_GONE);
                }
            }
            Some(PageAction::OpenPrompt {
                text,
                project,
                source,
            }) => self.open_prompt_from_html(text, project, source, attaching_new),
            Some(PageAction::RunAction {
                request,
                action,
                confirm,
                user_activation,
            }) => {
                let clicks = self.panel.html_action(action);
                let clicks = clicks.map(|its| its.activated(user_activation));
                match (clicks, confirm) {
                    (None, _) => {
                        self.html.settle(request, Err(PAGE_IS_GONE.to_owned()));
                    }
                    (Some(clicks), Some(question)) => {
                        let confirm = self.html.confirm(request, &question, clicks);
                        self.tell(confirm);
                    }
                    (Some(clicks), None) => self.run_html_action(request, clicks),
                }
            }
            Some(PageAction::ReadThreadDetails { request, read }) => {
                let Some(link) = &self.board.link else {
                    self.html.settle(request, Err(GATEWAY_IS_AWAY.to_owned()));
                    return;
                };
                let (details, done) = (link.ask(read), self.done.clone());
                self.runtime.spawn(async move {
                    let details = details.await.map_err(|error| paired::words(&error));
                    let _ = done.send(Done::HtmlDetailsRead(request, details));
                });
            }
            Some(PageAction::KeyDown { .. } | PageAction::KeyUp(_) | PageAction::PointerDown) => {
                self.you.uses();
            }
        }
    }

    fn open_thread_from_html(&self, thread: ThreadId) {
        self.tell(json!({"heard": "open_thread_from_html", "thread": thread}));
    }

    fn open_prompt_from_html(
        &mut self,
        text: String,
        project: Option<ProjectId>,
        source: Option<(ExtensionId, String)>,
        attaching_new: bool,
    ) {
        let state = &self.board.index.state;
        let thread = self.html.key().and_then(|key| match key.location {
            PageLocation::Thread(thread) => Some(thread),
            _ => None,
        });
        let prompt_source = source.and_then(|(ext, src)| state.prompt_source(ext, src));
        let resolved = project
            .filter(|project| state.projects.contains_key(project))
            .or_else(|| {
                thread
                    .and_then(|thread| self.board.index.threads.get(&thread))
                    .map(|listed| listed.project)
            })
            .or_else(|| {
                prompt_source
                    .as_ref()
                    .and_then(|ps| state.prompt_project(ps.extension, &ps.source))
            });
        let has_text = !self.board.drafts().text(&Of::New).trim().is_empty();
        let has_files = !self.board.drafts().attached(&Of::New).is_empty();
        let has_in_flight = attaching_new || self.arriving.contains_key(&Of::New);
        if has_text || has_files || has_in_flight {
            let confirm = self.html.confirm_prompt(
                "Replace your draft in New thread?",
                text,
                resolved,
                prompt_source,
            );
            self.tell(confirm);
            return;
        }
        self.apply_prompt_from_html(text, resolved, prompt_source);
    }

    fn apply_prompt_from_html(
        &mut self,
        text: String,
        project: Option<ProjectId>,
        source: Option<PromptSource>,
    ) {
        *self.draft_generations.entry(Of::New).or_default() += 1;
        self.board.replace_prompt(&text, source, project.is_none());
        self.tell_each(writing::replaced(&self.board, &Of::New, &text));
        match project {
            Some(project) => self.starting.go_to(&self.board.index, project),
            None => self.starting.choose_project(),
        }
        self.flush();
        self.tell(json!({
            "heard": "open_prompt_from_html",
            "project": project,
            "needs_project": project.is_none(),
        }));
    }

    fn run_html_action(&mut self, request: RequestRef, clicks: Clicks<ClickInPanel>) {
        let (thread, told) = (clicks.asked.thread, clicks.told());
        self.does_then(clicks, move |ended| {
            Done::HtmlActionEnded(request, thread, told, ended)
        });
        self.tell_panel();
    }

    fn page_of(&self, of: Option<&ShownId>) -> Option<&Conversation<ToApp>> {
        let Some(thing) = of else {
            return Some(&self.page);
        };
        let large = self.large.as_ref().filter(|large| large.is(thing));
        large.map(|large| &large.page)
    }

    fn frame(&self, id: Option<u64>, of: Option<PageOf>, path: &str) {
        let of = match &of {
            None => None,
            Some(PageOf::Thing(thing)) => Some(thing),
            Some(PageOf::Html) => {
                return self.reply(id, Ok(frame(self.html.server().frame(path))));
            }
        };
        let Some(page) = self.page_of(of) else {
            return self.reply(id, Err(ISNT_THERE.into()));
        };
        let ear = self.ear.clone();
        page.serves().frame(path, move |found| {
            ear(answer_to(id, found.map(frame)).to_string());
        });
    }

    fn serves(&self, id: Option<u64>, of: Option<PageOf>, path: &str) {
        let page = match &of {
            None => self.page_of(None),
            Some(PageOf::Thing(thing)) => self.page_of(Some(thing)),
            Some(PageOf::Html) => None,
        };
        let Some(page) = page else {
            return self.reply(id, Err(ISNT_THERE.into()));
        };
        let (ear, handed, runtime) = (
            self.ear.clone(),
            self.handed.to_read_once.clone(),
            self.runtime.clone(),
        );
        page.serves().media(path, move |found| {
            let _here = runtime.enter();
            meh_telemetry::blocking(move || {
                let served = match found {
                    Ok((mime, bytes)) => match handed.over(&bytes) {
                        Ok(picture) => Ok(json!({"mime": mime, "picture": picture})),
                        Err(error) => Err(error.to_string()),
                    },
                    Err(not_shown) => Ok(json!({"status": not_shown.status()})),
                };
                ear(answer_to(id, served).to_string());
            });
        });
    }

    fn jump(&mut self, typed: String) {
        self.looking.start(&typed);
        self.tell_found(&typed);
        let titles = Typed::read(&self.board.index, &typed).titles();
        let Some((titles, link)) = titles.zip(self.board.link.as_ref()) else {
            return;
        };
        let (asked, done) = (link.ask(titles), self.done.clone());
        self.runtime.spawn(async move {
            let _ = done.send(Done::Titles(typed, asked.await));
        });
    }

    fn tell_found(&self, typed: &str) {
        let connected = self.has_synced && !self.is_disconnected();
        let groups = view::found(&self.board.index, typed, &self.looking, now_ms(), connected);
        self.tell(json!({"heard": "found", "typed": typed, "groups": groups}));
    }

    fn open_link(&mut self, url: &str) {
        if let Some(thread) = meh_client::read_link(url) {
            return self.go(thread);
        }
        if said::opens_outside(url) {
            self.tell(json!({"heard": "open_link", "url": url}));
        }
    }

    fn page_said(&mut self, said: Value) {
        let thread = self.page.thread();
        let wants = self.page.heard(said, &mut self.board);
        if let Some((thread, wants)) = thread.zip(wants) {
            self.wants(thread, wants, None);
        }
    }

    fn panels_page_said(&mut self, thing: ShownId, said: Value) {
        let Some(large) = self.large.as_mut().filter(|large| large.is(&thing)) else {
            return;
        };
        if let Some(wants) = large.page.heard(said, &mut self.board) {
            let thread = large.its.thread;
            self.wants(thread, wants, Some(thing));
        }
    }

    fn opens_shown(&self, thread: ThreadId, said: &str) {
        let Some(BlockRef { seq, index }) = BlockRef::read(said) else {
            return;
        };
        let event = self.page.event_at(seq).or_else(|| {
            self.large
                .as_ref()
                .and_then(|large| large.page.event_at(seq))
        });
        let at = At { seq, index };
        let block = event.as_ref().and_then(|it| it.kind.content().get(index));
        let row = block.map(|block| Row::thing(&Thing::shown(at, 0, block), str::to_owned));
        self.tell(json!({
            "heard": "open_panel",
            "thread": thread,
            "thing": ShownId::Block(at),
            "title": row.as_ref().map(|row| &row.tab.name),
            "about": row.as_ref().map(|row| &row.about),
        }));
    }

    fn opens_gallery(
        &mut self,
        thread: ThreadId,
        items: Vec<meh_client::said::GalleryItem>,
        at: usize,
    ) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            match items.into_iter().next().unwrap() {
                meh_client::said::GalleryItem::Block { at } => {
                    self.opens_shown(thread, &format!("{}/{}", at.seq, at.index));
                }
                meh_client::said::GalleryItem::File { path, mime, bytes } => {
                    let mime = mime
                        .or_else(|| meh_proto::cards::mime_of(&path).map(str::to_owned))
                        .unwrap_or_else(|| "image/png".to_owned());
                    self.file_meta
                        .insert(path.clone(), (mime, bytes.unwrap_or(0)));
                    self.tell(json!({
                        "heard": "open_panel",
                        "thread": thread,
                        "thing": ShownId::File(path.clone()),
                        "title": files::name_of(&path),
                        "about": meh_proto::thing::Kind::Picture.word(),
                    }));
                }
            }
            return;
        }
        self.gallery_seq += 1;
        let id = self.gallery_seq.to_string();
        let title = format!("{} images", items.len());
        self.galleries.insert(id.clone(), (items, at));
        self.tell(json!({
            "heard": "open_panel",
            "thread": thread,
            "thing": ShownId::Gallery(id),
            "title": title,
            "about": meh_proto::thing::Kind::Picture.word(),
        }));
    }

    fn wants(&mut self, thread: ThreadId, wants: Wants, of: Option<ShownId>) {
        match wants {
            Wants::Unsent(changed) => self.unsent_changed(changed),
            Wants::Answers { typed, .. } => {
                self.tell_each(writing::taken(&self.board, &Of::Thread(thread), &typed))
            }
            Wants::Thread(thread) => self.go(thread),
            Wants::ThreadThing {
                thread,
                at,
                title,
                kind,
            } => {
                let at = At {
                    seq: at.seq,
                    index: at.index,
                };
                self.tell(json!({
                    "heard": "open_panel",
                    "thread": thread,
                    "thing": ShownId::Block(at),
                    "title": title,
                    "about": kind.word(),
                }));
            }
            Wants::Link(url) | Wants::LinkOutside(url) => {
                self.open_link(&url);
                self.sees(thread, &Key::Page(url));
            }
            Wants::Panel(Opens::Attachment, detail) => self.opens_shown(thread, &detail),
            Wants::Panel(Opens::Changes, detail) => {
                let asked = (!detail.is_empty()).then(|| json!({CHANGE: detail}));
                self.opens_panel(thread, CHANGE, None, asked.as_ref());
            }
            Wants::Panel(Opens::File, detail) => {
                if let Some(link) = &self.board.link {
                    let path = detail;
                    self.opens_file(link, Linked { thread, path });
                }
            }
            Wants::Gallery { items, at } => self.opens_gallery(thread, items, at),
            Wants::Screen(ScreenRef { by, id }) => {
                self.tell(json!({
                    "heard": "open_panel",
                    "thread": thread,
                    "panel": "screen",
                    "at": {"by": by, "id": id},
                }));
            }
            Wants::Panel(..) => self.says_trouble(ON_YOUR_COMPUTER),
            Wants::SignIn => {
                let index = &self.board.index;
                if let Some(listed) = index.threads.get(&thread) {
                    let (profile, device) = (listed.summary.profile, listed.worker);
                    self.asks_to_sign_in(profile, Some(device), index.lives_in(thread));
                }
            }
            Wants::TurnOn => {
                self.says_trouble("Turn it on on your computer, under Settings, then Extensions");
            }
            Wants::ChangeLimit => {
                self.says_trouble("Change it on your computer, under Settings, then Devices");
            }
            Wants::Copy(text) => self.tell(json!({"heard": "copy", "text": text})),
            Wants::CopyBlock(block) => self.copy_block(of, block),
            Wants::SaveBlock(block) => self.save_block(of, block),
            Wants::CopyFile(path) => self.copy_file(of, path),
            Wants::SaveFile(path) => {
                let started = self.saves(Linked { thread, path });
                self.reply(None, started.map(|()| Value::Null));
            }
            Wants::Queues { goes } => self.tell(json!({"heard": "queues", "on": goes})),
            Wants::Place(_) => self.you.scrolls(Instant::now()),
            Wants::Pressed | Wants::Key { .. } => self.you.uses(),
            Wants::Released(_) | Wants::Closable | Wants::System { .. } | Wants::Entered => {}
        }
    }

    fn go(&mut self, thread: ThreadId) {
        self.you.chooses(Some(thread), now_ms());
        self.tell(json!({"heard": "go", "thread": thread}));
    }

    fn says_trouble(&self, words: &str) {
        self.tell(json!({"heard": "trouble", "text": words}));
    }

    fn copy_block(&self, of: Option<ShownId>, at: BlockRef) {
        let page = self.page_of(of.as_ref());
        let Some((block, asked)) = page.and_then(|page| page.copies_block(at)) else {
            return;
        };
        let (ear, handed) = (self.ear.clone(), self.handed.to_read_once.clone());
        self.runtime.spawn(async move {
            let bytes = asked.await;
            meh_telemetry::blocking(move || {
                let said = bytes
                    .map_err(|error| paired::words(&error))
                    .and_then(|bytes| {
                        copied(&block, bytes, &handed).map_err(|error| error.to_string())
                    });
                let trouble = |text| json!({"heard": "trouble", "text": text});
                ear(said.unwrap_or_else(trouble).to_string());
            });
        });
    }

    fn copy_file(&self, of: Option<ShownId>, path: String) {
        let page = self.page_of(of.as_ref());
        let Some((block, asked)) = page.and_then(|page| page.copies_file(path)) else {
            return;
        };
        let (ear, handed) = (self.ear.clone(), self.handed.to_read_once.clone());
        self.runtime.spawn(async move {
            let bytes = asked.await;
            meh_telemetry::blocking(move || {
                let said = bytes
                    .map_err(|error| paired::words(&error))
                    .and_then(|bytes| {
                        copied(&block, bytes, &handed).map_err(|error| error.to_string())
                    });
                let trouble = |text| json!({"heard": "trouble", "text": text});
                ear(said.unwrap_or_else(trouble).to_string());
            });
        });
    }

    fn save_block(&mut self, of: Option<ShownId>, at: BlockRef) {
        let page = self.page_of(of.as_ref());
        let Some((name, asked)) = page.and_then(|page| page.saves_block(at)) else {
            return;
        };
        let (folder, done) = (self.savings.a_folder(), self.done.clone());
        self.runtime.spawn(async move {
            let kept = match asked.await {
                Ok(bytes) => savings::keeps(folder, &name, &bytes).map_err(|it| it.to_string()),
                Err(error) => Err(paired::words(&error)),
            };
            let kept = kept.map_err(|why| format!("Couldn't save {name}: {why}"));
            let _ = done.send(Done::KeptBlock(kept));
        });
    }

    fn opens_panel(&self, thread: ThreadId, what: &str, at: Option<&Value>, asked: Option<&Value>) {
        match what_opens(&self.board.index, what) {
            Some(panel) => self.tell(panel::opens(thread, panel, at, asked)),
            None => {
                let why = self.why_no_panels().map(|why| sentence(&why));
                self.says_trouble(why.as_deref().unwrap_or(ON_YOUR_COMPUTER));
            }
        }
    }

    fn clicks(&mut self, id: Option<u64>, click: Click) {
        let thread = click.thread;
        if panel::is_clicking(&self.board, thread, &click.panel) {
            return self.reply(id, Ok(Value::Null));
        }
        let clicks = match click.clicks() {
            Ok(clicks) => clicks,
            Err(why) => return self.reply(id, Err(why)),
        };
        self.does_then(clicks, move |ended| Done::Clicked(thread, ended));
        self.tell_panel();
        self.reply(id, Ok(Value::Null));
    }

    fn clicked(&mut self, thread: ThreadId, ended: Option<Ended<Clicked>>) {
        self.dirty = true;
        let clicked = match ended {
            Some(Ok(clicked)) => clicked,
            Some(Err(why)) => {
                let Problem { what, why, .. } = *why.problem;
                return self.says_trouble(&format!("{what}: {why}"));
            }
            None => return,
        };
        let Did::Done {
            thread: started, ..
        } = &clicked.did
        else {
            return;
        };
        if let Some(started) = started.filter(|_| self.page.thread() == Some(thread)) {
            self.go(started);
        }
    }

    fn opens_file(&self, link: &Link, linked: Linked) {
        let (link, done) = (link.clone(), self.done.clone());
        self.runtime.spawn(async move {
            let (thread, name) = (linked.thread, files::name_in(&linked.path));
            let opened = files::open(&link, linked).await;
            let opened = opened.map_err(|error| format!("Couldn't open {name}: {error}"));
            let _ = done.send(Done::Opened(thread, opened));
        });
    }

    fn opened(&mut self, thread: ThreadId, opened: Opened) {
        let at = match opened {
            Opened::Saves { path } => {
                let started = self.saves(Linked { thread, path });
                return self.reply(None, started.map(|()| Value::Null));
            }
            Opened::View {
                path,
                mime,
                kind: meh_proto::cards::Kind::Picture,
                size,
            } => {
                if self.page.thread() == Some(thread) {
                    self.page.look_at_file(path, mime, size);
                }
                return;
            }
            Opened::View {
                path,
                mime,
                kind,
                size,
            } => {
                if self.page.thread() == Some(thread) {
                    self.file_meta.insert(path.clone(), (mime, size));
                    self.tell(json!({
                        "heard": "open_panel",
                        "thread": thread,
                        "thing": ShownId::File(path.clone()),
                        "title": files::name_of(&path),
                        "about": kind.thing().word(),
                    }));
                }
                return;
            }
            Opened::Text {
                path,
                line: Some(line),
            } => json!({FILE: path, "line": line}),
            Opened::Text { path, line: None } => json!({FILE: path}),
        };
        if self.page.thread() == Some(thread) {
            self.opens_panel(thread, FILE, Some(&at), None);
        }
    }

    fn saves(&mut self, linked: Linked) -> Result<(), String> {
        let link = self.board.link.as_ref().ok_or("This phone isn't paired")?;
        let done = self.done.clone();
        let tell = move |id, went| drop(done.send(Done::Went(id, went)));
        self.savings.starts(&self.runtime, link, linked, tell)?;
        self.tell(self.savings.said());
        Ok(())
    }

    fn hand_over_saved(&mut self) {
        if self.is_locked() || self.shut_out.is_shut_out() {
            return;
        }
        for save in self.savings.hands_over() {
            self.tell(save);
        }
    }

    fn unsent_changed(&mut self, changed: Changed) {
        match changed {
            Changed::Stays => {}
            Changed::NeverStarted(project) => {
                self.page.close();
                self.start_over(project);
            }
            Changed::GoesBack(unsent) => {
                self.page.close();
                self.takes_back(unsent);
            }
        }
        self.flush();
    }

    fn does(&mut self, thread: ThreadId, does: Does) {
        let told: ToThread = match does {
            Does::Read => {
                self.board.read(thread);
                return;
            }
            Does::Unread => {
                self.you.leaves_unread(thread);
                MarkUnread { thread }.into()
            }
            Does::Archive => {
                self.leave(thread);
                ArchiveThread { thread }.into()
            }
            Does::Restore => RestoreThread { thread }.into(),
            Does::Detach => DetachThread { thread, was: None }.into(),
            Does::Stop => match self.page.stops(thread) {
                Some(stops) => stops.into(),
                None => return,
            },
            Does::Pin { pinned } => PinThread { thread, pinned }.into(),
            Does::Choose { choice } => ChooseModel {
                thread,
                choice,
                was: None,
            }
            .into(),
            Does::Rename { title } => RenameThread {
                thread,
                title,
                was: None,
            }
            .into(),
        };
        self.board.tell(told);
    }

    fn leave(&self, away: ThreadId) {
        let open = self.page.thread();
        let left = open.and_then(|open| sidebar::project_left(&self.board.index, open, away));
        if let Some(project) = left {
            self.tell(json!({"heard": "left", "project": project}));
        }
    }

    fn start_over(&self, project: ProjectId) {
        self.tell(json!({"heard": "start_over", "project": project}));
    }

    fn takes_back(&mut self, message: MessageId) {
        if let Some(back) = self.board.takes_back(message) {
            self.fills_in(back);
        }
    }

    fn fills_in(&mut self, its: FilledIn) {
        self.board.clear_prompt_source(&Of::New);
        self.starting.again(its.project, its.start);
        self.dirty = true;
        self.tell(writing::back(&Of::New, &its.text));
        self.tell(writing::attached(&self.board, &Of::New));
        self.start_over(its.project);
    }

    fn can_write_to(&self, thread: ThreadId) -> Result<(), String> {
        let listed = self.board.index.threads.get(&thread);
        let waits_on_the_gateway = self.board.index.starting.contains_key(&thread);
        match listed.is_some_and(is_starting) && !waits_on_the_gateway {
            true => Err("This thread hasn't started yet. Give it a second".into()),
            false => Ok(()),
        }
    }

    fn send_note(&mut self, id: Option<u64>, thread: ThreadId, text: &str) {
        let (text, glass) = (text.trim(), self.screens.glass());
        let (which, things) = (glass.which().cloned(), glass.things());
        drop(glass);
        let has_all = !text.is_empty() && !things.is_empty();
        let Some(which) = which.filter(|which| which.0 == thread && has_all) else {
            return self.reply(id, Ok(Value::Null));
        };
        if let Err(why) = self.can_write_to(thread) {
            return self.reply(id, Err(why));
        }
        self.board.types(&Of::note(thread), text);
        let written = self.board.drafts().noted(thread, &things, text);
        if self.page.write(&mut self.board, thread, written).is_none() {
            return self.reply(id, Err("That thread isn't there any more".into()));
        }
        self.screens.glass().was_sent(&which);
        self.tell(json!({"heard": "glass"}));
        self.flush();
        self.reply(id, Ok(Value::Null));
    }

    fn say(&mut self, id: Option<u64>, thread: ThreadId, text: &str, files: &[FileId]) {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return self.reply(id, Ok(Value::Null));
        }
        if let Err(why) = self.can_write_to(thread) {
            return self.reply(id, Err(why));
        }
        let listed = self.board.index.threads.get(&thread);
        let asks = listed.is_some_and(|listed| listed.summary.question.is_some());
        let of = Of::Thread(thread);
        let is_command =
            goal::is_command(text) || self.offers.names_a_command(&Whose::Thread { thread }, text);
        if files.is_empty() && asks && !is_command {
            let replied = self.page.reply(&self.board, text);
            self.you.is_written_in(thread);
            return self.reply(id, replied.map(|()| json!({"answered": true})));
        }
        self.you.is_written_in(thread);
        let written = match self.board.drafts().written(&of, text, files) {
            Ok(written) => written,
            Err(why) => return self.reply(id, Err(why)),
        };
        if self.page.write(&mut self.board, thread, written).is_none() {
            return self.reply(id, Err("That thread isn't there any more".into()));
        }
        self.tell_each(writing::taken(&self.board, &of, text));
        self.flush();
        self.reply(id, Ok(json!({"answered": false})));
    }

    fn start(&mut self, id: Option<u64>, project: ProjectId, text: &str, files: &[FileId]) {
        if self.board.drafts().needs_project() {
            return self.reply(id, Err("Choose a project first.".into()));
        }
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return self.reply(id, Err("Say what it should do first".into()));
        }
        let index = &self.board.index;
        let start = self.starting.in_project(index, project);
        let Some((profile, choice)) = start.profile.zip(start.choice(index, project)) else {
            let why = "No profile can start threads in this project. Add one under Profiles";
            return self.reply(id, Err(why.into()));
        };
        let on = start.on.unwrap_or(Where::Anywhere);
        let wanted = (project, Wanted::AS_PICKED);
        let signs_in_on = compose::signs_in_on(index, wanted, profile, &choice.model, &on);
        let signs_in_on = match signs_in_on {
            Ok(signs_in_on) => signs_in_on,
            Err(why) => return self.reply(id, Err(why)),
        };
        let habitat = signs_in_on.map(|device| index.state.habitat_on(project, device));
        let written = self.board.drafts().written(&Of::New, text, files);
        let Written { content, origin } = match written {
            Ok(written) => written,
            Err(why) => return self.reply(id, Err(why)),
        };
        let prompt_source = (!self.board.index.state.is_for_chats(project))
            .then(|| self.board.drafts().prompt_source(&Of::New).cloned())
            .flatten();
        let start = StartThread {
            id: ThreadId::made_at(now_ms()),
            on,
            project,
            profile,
            choice,
            content,
            parent: None,
            sender: None,
            title: None,
            notes: Notes::new(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source,
        };
        let thread = start.id;
        self.starting = Starting::default();
        let started = self.page.start(&mut self.board, start, origin);
        if started.is_some() {
            self.tell_each(writing::taken(&self.board, &Of::New, text));
            self.flush();
        }
        self.reply(id, Ok(json!(thread)));
        if signs_in_on.is_some() {
            self.asks_to_sign_in(profile, signs_in_on, habitat);
        }
    }

    fn pair(&mut self, id: Option<u64>, link: &str, code: &str, name: String) {
        let (addresses, code) = match paired::invited(link, code) {
            Ok(invited) => invited,
            Err(why) => return self.reply(id, Err(why.into())),
        };
        self.pairing_attempt += 1;
        let attempt = self.pairing_attempt;
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let paired = paired::pairs(addresses, code, name).await;
            let _ = done.send(Done::Paired(attempt, paired, id));
        });
    }
}

#[cfg(test)]
mod tests;
