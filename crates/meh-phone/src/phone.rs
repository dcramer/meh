use crate::{
    folded::{self, Folded},
    handed::{AllHanded, Handed},
    keys::{self, Keys},
    last::{self, Last},
    load,
    lock::{self, Choice, Lock, Moment},
    menu::Pick,
    models::Models,
    naming::name_to_pair_with,
    older_drafts::{self, OlderDrafts},
    panel::{
        self, Click, Panel,
        large::{Large, Opens as OpensThing},
        overview::{Around as AroundList, Listing, SLOW, is_only_for_a_computer},
    },
    profiles,
    savings::{self, Savings},
    screens::{
        Eye, Screens, Which,
        glass::{Does as OnGlass, Glass, Wants as FromGlass},
        locked,
    },
    sign_ins::{self, Goes},
    skills,
    speech::Speech,
    starting::Starting,
    todos, usage, view,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use jiff::tz::TimeZone;
use meh_client::{
    acts::{Act, Ended, SignsIn},
    agent_sign_in::AgentSignIn,
    answers::Answer,
    asks::how_to_resume,
    blocks::{self, Clip},
    board::{Board, Changed, Happened, Notice, Problem, Stores},
    compose,
    conversation::{Around, Came, Conversation, Own, View, Waiting, Wants},
    copies::Copies,
    door::Door,
    drafts::{self, Brings, Of, Written, Wrote},
    fence::Fence,
    files::{self, Linked, Opened},
    frames,
    here::Here,
    link::{Following, Link, Network, Told, forget_this_app, needs_a_newer_mehd},
    look::{Look, Theme},
    mock::{Mock, Pacing, Scenario},
    notifications::{self, History},
    now_ms,
    outbox::{Outbox, is_starting},
    overview::Row,
    query::LiveQuery,
    reach::nobody_answers_at,
    returning::{Place, Returning, is_a_while_ago},
    said::{self, BlockRef, Opens},
    saving::Went,
    search::{Looking, Typed},
    sidebar,
    skills::Offers,
    tabs::Key,
    tells::{Host, Platform},
    to_thread::ToThread,
    usage::EachDayKept,
    views::{CHANGE, FILE, needs_a_newer_gateway, what_opens},
    words::sentence,
};
use meh_link::{
    api::{
        Hidden, InTurn, Input, News, OnScreen, Said, Scope, ScreenRef, StartThread, Whose,
        agents::InstallAgent,
        devices::GetLoad,
        notifications::{PushRegistration, RegisterPush, SayHere, SayWhatRings},
        profiles::{
            AddProfile, EndAgentSignIn, FinishChatGptSignIn, GetAccounts, GroupProfile,
            ProfileSource, RemoveProfile, RenameProfile, SignInToAgent, StartChatGptSignIn,
        },
        screen::FollowScreen,
        settings::Change,
        sign_ins::SignInTo,
        threads::{
            AnswerQuestion, ArchiveThread, ChooseModel, MarkUnread, PinThread, RenameThread,
            RestoreThread, ThreadsFound, UseScreen,
        },
        updates::{CheckAgent, UpdateAgent},
        views::{Clicked, Did},
    },
    client::{self, ClientError, Paired},
    habitat::{HabitatKind, Wanted},
    keys::{DeviceKey, replace_private},
    pairing::{Code, DeviceKind, Introduction},
    reporting,
    shared::{self, Profile, Where},
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    extension::Notes,
    id::{DeviceId, FileId, KeyId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::{Account, Harness},
    thing::{At, Thing},
    thread::Needs,
    words,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::MissedTickBehavior,
};

const EARLY: usize = 50;
const LOCAL_BYTES: u64 = 100_000_000;

const A_MINUTE: Duration = Duration::from_secs(60);
const WAITS_FOR_THE_BROWSER: Duration = Duration::from_secs(10 * 60);

pub type Ear = Arc<dyn Fn(String) + Send + Sync>;

pub struct Phone {
    asks: UnboundedSender<Asked>,
    ear: Ear,
    fence: Arc<Mutex<Fence>>,
    glass: Arc<Mutex<Glass>>,
    speech: Speech,
    _network: Network,
}

#[derive(Debug, Deserialize)]
struct Asked {
    #[serde(default)]
    id: Option<u64>,
    #[serde(flatten)]
    ask: Ask,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
enum UsageShown {
    Page,
    Sheet,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
enum Ask {
    Pair {
        link: String,
        #[serde(default)]
        code: String,
        name: String,
        model: String,
    },
    Mock {
        #[serde(default)]
        scenario: Option<String>,
        #[serde(default)]
        instant: bool,
    },
    Forget,
    InFront,
    InBack,
    MayNotify {
        on: bool,
    },
    RegisterPush {
        #[serde(default)]
        push: Option<PushRegistration>,
    },
    FallsAsleep,
    LookAgain,
    SeeNotifications,
    ReadNotifications {
        ids: Vec<String>,
    },
    ClearNotifications {
        ids: Vec<String>,
    },
    History {
        on: bool,
        #[serde(default)]
        security: bool,
    },
    TurnSecurity {
        entry: String,
    },
    OlderHistory,
    Zone {
        name: String,
        #[serde(default)]
        is_24_hour: Option<bool>,
    },
    Covered {
        on: bool,
    },
    Leaving,
    Lock,
    Unlock,
    ChooseLock {
        on: bool,
    },
    Theme {
        theme: Theme,
        dark: bool,
    },
    Open {
        thread: ThreadId,
    },
    Close,
    Chose {
        #[serde(default)]
        thread: Option<ThreadId>,
    },
    Fold {
        thread: ThreadId,
    },
    PageSaid {
        said: Value,
        #[serde(default)]
        of: Option<At>,
    },
    CopyMessage,
    Dismiss,
    OpenLink {
        url: String,
    },
    Say {
        thread: ThreadId,
        text: String,
        #[serde(default)]
        files: Vec<FileId>,
    },
    Compose {
        project: ProjectId,
    },
    Pick {
        pick: Pick,
    },
    FindChoices {
        list: String,
        typed: String,
    },
    Start {
        project: ProjectId,
        text: String,
        #[serde(default)]
        files: Vec<FileId>,
    },
    Tell {
        thread: ThreadId,
        command: Does,
    },
    Answer {
        thread: ThreadId,
        #[serde(default)]
        question: Option<QuestionId>,
        text: String,
    },
    Served {
        path: String,
        #[serde(default)]
        of: Option<At>,
    },
    Frame {
        path: String,
        #[serde(default)]
        of: Option<At>,
    },
    Jump {
        typed: String,
    },
    Draft {
        key: String,
        text: String,
        set: u64,
    },
    Attach {
        key: String,
        name: String,
        path: PathBuf,
        set: u64,
    },
    Detach {
        key: String,
        file: FileId,
    },
    Skills {
        #[serde(default)]
        thread: Option<ThreadId>,
        #[serde(default)]
        project: Option<ProjectId>,
        text: String,
        cursor: usize,
    },
    ReviewSkill {
        skill: skills::ToReview,
    },
    TurnSkillOn {
        skill: skills::ToReview,
        sum: String,
    },
    LeaveSkillOff {
        skill: skills::ToReview,
    },
    Usage {
        by: UsageShown,
        on: bool,
    },
    DeviceLoad {
        #[serde(default)]
        device: Option<DeviceId>,
    },
    RenameProfile {
        profile: ProfileId,
        name: String,
    },
    GroupProfile {
        profile: ProfileId,
        #[serde(default)]
        group: Option<String>,
    },
    RemoveProfile {
        profile: ProfileId,
    },
    GetAccounts {
        device: DeviceId,
    },
    InstallAgent {
        device: DeviceId,
        harness: String,
    },
    CheckAgent {
        harness: String,
    },
    UpdateAgent {
        harness: String,
    },
    AddFoundProfile {
        harness: String,
        account: Account,
        #[serde(default)]
        group: Option<String>,
    },
    AddKeyProfile {
        device: DeviceId,
        harness: String,
        key: String,
        #[serde(default)]
        profile: Option<ProfileId>,
        #[serde(default)]
        group: Option<String>,
    },
    AddProviderProfile {
        provider: String,
        key: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        agents: Vec<String>,
        #[serde(default)]
        profile: Option<ProfileId>,
        #[serde(default)]
        group: Option<String>,
    },
    LookAtKey {
        #[serde(default)]
        key: Option<KeyId>,
    },
    TurnKeyAgent {
        key: KeyId,
        harness: String,
        on: bool,
        #[serde(default)]
        sure: bool,
    },
    TurnKeyModels {
        key: KeyId,
        models: BTreeSet<String>,
        on: bool,
    },
    AddCloudProfile {
        device: DeviceId,
        project: String,
        #[serde(default)]
        location: String,
        #[serde(default)]
        profile: Option<ProfileId>,
        #[serde(default)]
        group: Option<String>,
    },
    StartAgentSignIn {
        device: DeviceId,
        harness: String,
        #[serde(default)]
        profile: Option<ProfileId>,
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        habitat: Option<HabitatKind>,
    },
    SendAgentSignInCode {
        code: String,
    },
    EndAgentSignIn,
    StartChatGptSignIn {
        #[serde(default)]
        profile: Option<ProfileId>,
    },
    FinishChatGptSignIn {
        back: String,
        device: DeviceId,
        #[serde(default)]
        profile: Option<ProfileId>,
        #[serde(default)]
        group: Option<String>,
    },
    SignIn {
        to: String,
    },
    StopSignIn,
    PutOff {
        key: String,
    },
    Look(panel::OnScreen),
    LookAway,
    List(Listing),
    ListAway,
    OpenThing(OpensThing),
    CloseThing,
    OpenPage {
        thread: ThreadId,
        url: String,
    },
    Click(Click),
    Picture {
        thread: ThreadId,
        path: String,
    },
    SaveFile {
        thread: ThreadId,
        path: String,
    },
    SaveThing(OpensThing),
    StopSaving {
        saving: u64,
    },
    Watch {
        watching: u64,
        thread: ThreadId,
        screen: ScreenRef,
        takes_video: bool,
    },
    Unwatch {
        watching: u64,
    },
    UseScreen {
        thread: ThreadId,
        screen: ScreenRef,
        inputs: Vec<Input>,
    },
    WhatIs {
        thread: ThreadId,
        screen: ScreenRef,
        x: f32,
        y: f32,
    },
    WriteNote {
        thread: ThreadId,
        text: String,
    },
    SendNote {
        thread: ThreadId,
        text: String,
    },
}

enum WhileLocked {
    Works,
    Waits,
    IsRefused,
}

impl Ask {
    fn while_locked(&self) -> WhileLocked {
        match self {
            Self::Lock
            | Self::Unlock
            | Self::InFront
            | Self::InBack
            | Self::MayNotify { .. }
            | Self::RegisterPush { .. }
            | Self::FallsAsleep
            | Self::LookAgain
            | Self::Leaving
            | Self::Covered { .. }
            | Self::Chose { .. }
            | Self::Theme { .. }
            | Self::Zone { .. }
            | Self::Draft { .. }
            | Self::WriteNote { .. }
            | Self::Attach { .. }
            | Self::Detach { .. }
            | Self::Look(_)
            | Self::LookAway
            | Self::List(_)
            | Self::ListAway
            | Self::CloseThing
            | Self::StopSaving { .. }
            | Self::Unwatch { .. } => WhileLocked::Works,
            Self::PageSaid { said, .. } if said::decides(said) => WhileLocked::IsRefused,
            Self::PageSaid { .. }
            | Self::Served { .. }
            | Self::Frame { .. }
            | Self::Open { .. }
            | Self::OpenLink { .. }
            | Self::OpenPage { .. }
            | Self::OpenThing(_)
            | Self::Close
            | Self::Fold { .. }
            | Self::Picture { .. }
            | Self::SaveFile { .. }
            | Self::SaveThing(_)
            | Self::Compose { .. }
            | Self::FindChoices { .. }
            | Self::Jump { .. }
            | Self::Skills { .. }
            | Self::ReviewSkill { .. }
            | Self::Usage { .. }
            | Self::DeviceLoad { .. }
            | Self::LookAtKey { .. }
            | Self::History { .. }
            | Self::OlderHistory
            | Self::TurnSecurity { .. }
            | Self::GetAccounts { .. }
            | Self::StartAgentSignIn { .. }
            | Self::EndAgentSignIn
            | Self::StartChatGptSignIn { .. }
            | Self::FinishChatGptSignIn { .. }
            | Self::SignIn { .. }
            | Self::StopSignIn => WhileLocked::Waits,
            Self::Pair { .. }
            | Self::Mock { .. }
            | Self::Forget
            | Self::ChooseLock { .. }
            | Self::Say { .. }
            | Self::Start { .. }
            | Self::Answer { .. }
            | Self::Tell { .. }
            | Self::Pick { .. }
            | Self::SeeNotifications
            | Self::ReadNotifications { .. }
            | Self::PutOff { .. }
            | Self::Click(_)
            | Self::ClearNotifications { .. }
            | Self::CopyMessage
            | Self::Dismiss
            | Self::Watch { .. }
            | Self::UseScreen { .. }
            | Self::WhatIs { .. }
            | Self::SendNote { .. }
            | Self::TurnSkillOn { .. }
            | Self::LeaveSkillOff { .. }
            | Self::RenameProfile { .. }
            | Self::GroupProfile { .. }
            | Self::RemoveProfile { .. }
            | Self::InstallAgent { .. }
            | Self::CheckAgent { .. }
            | Self::UpdateAgent { .. }
            | Self::AddFoundProfile { .. }
            | Self::AddKeyProfile { .. }
            | Self::AddCloudProfile { .. }
            | Self::AddProviderProfile { .. }
            | Self::TurnKeyAgent { .. }
            | Self::TurnKeyModels { .. }
            | Self::SendAgentSignInCode { .. } => WhileLocked::IsRefused,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Does {
    Stop,
    Pin { pinned: bool },
    Choose { choice: ModelChoice },
    Rename { title: String },
    Read,
    Unread,
    Archive,
    Restore,
}

const LEFT: &str = "This phone left its gateway";
const DOESNT_MANAGE: &str = "Sign in on your computer";
const ON_YOUR_COMPUTER: &str = "Open that in meh on your computer";
const ISNT_THERE: &str = "That isn't open any more";
const ISNT_OPEN: &str = "That sign-in isn't open any more";

enum Done {
    Paired(Result<Box<(Paired, DeviceKey)>, String>, Option<u64>),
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
    PictureFailed(ThreadId, String),
    KeptBlock(Result<PathBuf, String>),
    Went(u64, Went),
    Attached(Option<u64>, Of, Result<drafts::Arrived, String>),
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
        let (done, finished) = unbounded_channel();
        for old in ["sidebar.json", "arrived.json"] {
            let _ = std::fs::remove_file(home.join(old));
        }
        let stores = stores_in(&home)?;
        let copies = Copies::ahead(&stores.local, EARLY);
        let savings = Savings::new(&home);
        let handed = AllHanded::new(&home);
        let fence = Arc::new(Mutex::new(Fence::raise()));
        let glass = Arc::<Mutex<Glass>>::default();
        let (board, happened) = Board::new(stores);
        let speech = Speech::start(&home, ear.clone(), &network.handle());
        let (page, came) = conversation(ear.clone(), copies.clone());
        let actor = Actor {
            fence: fence.clone(),
            lock: Lock::load(lock::file(&home)),
            folded: Folded::load(folded::file(&home)),
            last: Last::load(last::file(&home)),
            here: Here::default(),
            returning: None,
            is_placed: false,
            was_seen: false,
            chose_ms: None,
            brings: None,
            told_new: None,
            large: None,
            told_lock: None,
            asked_while_locked: Vec::new(),
            answered_early: Vec::new(),
            home,
            mock: None,
            ear: ear.clone(),
            eye,
            screens: Screens::seen_through(glass.clone()),
            lacks: vec![],
            runtime: network.handle(),
            board,
            starting: Starting::default(),
            models: Models::default(),
            looking: Looking::default(),
            usage: None,
            usage_shown: BTreeSet::new(),
            load: None,
            keys: Keys::default(),
            panel: Panel::default(),
            offers: Offers::default(),
            standing: Standing::Unpaired,
            last_heard_ms: None,
            drafts_set: 0,
            may_notify: None,
            push: None,
            told_outbox: 0,
            has_synced: false,
            news: None,
            page,
            waiting: None,
            can_dismiss: false,
            copies,
            done,
            outside: BTreeMap::new(),
            dirty: false,
            history: None,
            in_front: false,
            covered: false,
            left_unread: None,
            look: Look::of(Theme::System, true),
            signs_in_to: None,
            in_browser: None,
            agent_sign_in: None,
            savings,
            handed,
        };
        network
            .handle()
            .spawn(actor.run(heard, finished, happened, came));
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

struct ToApp {
    ear: Ear,
    of: Option<At>,
}

impl View for ToApp {
    fn run(&self, script: &str) {
        (self.ear)(json!({"heard": "page", "js": script, "of": self.of}).to_string());
    }
}

fn conversation(ear: Ear, copies: Copies) -> (Conversation<ToApp>, UnboundedReceiver<Came>) {
    let (mut page, came) = page(ToApp { ear, of: None }, copies);
    page.set_inset(ABOVE_THE_COMPOSER, false);
    (page, came)
}

fn page(to: ToApp, copies: Copies) -> (Conversation<ToApp>, UnboundedReceiver<Came>) {
    let own = Own {
        host: Host {
            platform: Platform::Mobile,
            has_panel: false,
            has_settings: false,
            is_rounded: false,
            frames: "meh-app://frame/".into(),
        },
        this_device: "this phone",
        before_a_shown_page: meh_pages::BEFORE_A_SHOWN_PAGE,
        model_viewer: meh_pages::MODEL_VIEWER,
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
    }
}

fn around(look: Look) -> Around {
    Around {
        look,
        pace: 1.,
        workers_here: BTreeSet::new(),
    }
}

struct FromOutside {
    id: Option<u64>,
    thread: ThreadId,
    question: Option<QuestionId>,
    text: String,
}

struct Actor {
    fence: Arc<Mutex<Fence>>,
    lock: Lock,
    folded: Folded,
    last: Last,
    here: Here,
    returning: Option<Returning>,
    is_placed: bool,
    was_seen: bool,
    chose_ms: Option<u64>,
    brings: Option<ThreadId>,
    told_new: Option<Value>,
    large: Option<Large<ToApp>>,
    told_lock: Option<Value>,
    asked_while_locked: Vec<Asked>,
    answered_early: Vec<FromOutside>,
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
    usage: Option<LiveQuery<EachDayKept>>,
    usage_shown: BTreeSet<UsageShown>,
    load: Option<LiveQuery<GetLoad>>,
    keys: Keys,
    panel: Panel,
    offers: Offers,
    standing: Standing,
    last_heard_ms: Option<u64>,
    drafts_set: u64,
    may_notify: Option<bool>,
    push: Option<Option<PushRegistration>>,
    told_outbox: usize,
    has_synced: bool,
    news: Option<Following<Told>>,
    page: Conversation<ToApp>,
    waiting: Option<(ThreadId, &'static str)>,
    can_dismiss: bool,
    copies: Copies,
    done: UnboundedSender<Done>,
    outside: BTreeMap<QuestionId, u64>,
    dirty: bool,
    history: Option<History>,
    in_front: bool,
    covered: bool,
    left_unread: Option<ThreadId>,
    look: Look,
    signs_in_to: Option<SignInTo>,
    in_browser: Option<shared::Whose>,
    agent_sign_in: Option<AgentSignIn>,
    savings: Savings,
    handed: AllHanded,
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

fn stores_in(home: &Path) -> io::Result<Stores> {
    let stores = Stores::open_after(home, |outbox| older_drafts(home, outbox))?;
    if drafts::folder(home).exists() {
        let _ = std::fs::remove_file(older_drafts::file(home));
    }
    stores.local.set_most(LOCAL_BYTES);
    Ok(stores)
}

fn older_drafts(home: &Path, outbox: &mut Outbox) -> Result<Vec<(Of, String)>, String> {
    let file = older_drafts::file(home);
    let mut older = OlderDrafts::load(&file).map_err(|error| error.to_string())?;
    if older.waits_for_a_gateway() {
        let paired = paired_with(home).ok_or("this phone isn't paired")?;
        older.hand_over(outbox, paired.gateway)?;
        older.save(&file).map_err(|error| error.to_string())?;
    }
    Ok(older.typed())
}

fn paired_with(home: &Path) -> Option<Paired> {
    let kept = std::fs::read(paired_file(home)).ok()?;
    serde_json::from_slice(&kept).ok()
}

fn paired_file(home: &Path) -> PathBuf {
    home.join("paired.json")
}

fn key_file(home: &Path) -> PathBuf {
    home.join("key")
}

fn words(error: &ClientError) -> String {
    match error {
        ClientError::Unreachable { address } => nobody_answers_at(std::slice::from_ref(address)),
        other => {
            let said = other.to_string();
            let mut letters = said.chars();
            letters.next().map_or(said.clone(), |first| {
                first.to_uppercase().chain(letters).collect()
            })
        }
    }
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
    fn tell(&self, said: Value) {
        (self.ear)(said.to_string());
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
        self.in_front && !self.is_locked()
    }

    fn tell_lock(&mut self) {
        let choice = self.lock.choice();
        let could_ask = self.board.link.is_some() && self.mock.is_none();
        let said = json!({
            "heard": "lock",
            "is_on": choice == Choice::On,
            "is_locked": self.is_locked(),
            "is_unasked": choice == Choice::Unasked && could_ask,
        });
        if self.told_lock.as_ref() != Some(&said) {
            self.tell(said.clone());
            self.told_lock = Some(said);
        }
    }

    fn unlock(&mut self) {
        self.lock.unlock();
        for asked in std::mem::take(&mut self.asked_while_locked) {
            self.ask(asked);
        }
        self.dirty = true;
        self.say_its_used();
        self.tell_lock();
        self.hand_over_saved();
    }

    fn set_standing(&mut self, standing: Standing) {
        if self.standing != standing {
            self.standing = standing;
            self.tell_standing();
        }
    }

    fn attached_to(&self, of: &Of) -> Value {
        let all = self.board.drafts().attached(of).iter();
        all.map(|file| json!({"id": file.id, "name": file.name, "path": file.path()}))
            .collect()
    }

    fn tell_attached(&self, of: &Of) {
        self.tell(json!({"heard": "attached", "key": of.key(), "attached": self.attached_to(of)}));
    }

    fn tell_drafts(&mut self) {
        self.drafts_set += 1;
        let drafts = self.board.drafts();
        let all = || drafts.iter().filter_map(|(of, _)| Some((of.key()?, of)));
        let typed: BTreeMap<_, _> = all().map(|(key, of)| (key, drafts.text(of))).collect();
        let attached: BTreeMap<_, _> = all().map(|(key, of)| (key, self.attached_to(of))).collect();
        self.tell(json!({"heard": "drafts", "drafts": typed, "attached": attached, "set": self.drafts_set}));
    }

    fn forgets_older_drafts(&self) {
        if self.mock.is_some() {
            return;
        }
        let _ = std::fs::remove_file(older_drafts::file(&self.home));
    }

    fn attach(&self, id: Option<u64>, of: Of, name: String, brings: Brings) {
        let (keeper, done) = (self.board.drafts().keeper(), self.done.clone());
        self.runtime.spawn(async move {
            let keeps = meh_telemetry::blocking(move || keeper.keep(&name, brings, now_ms()));
            let kept = keeps.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = done.send(Done::Attached(id, of, kept));
        });
    }

    fn put_back(&mut self, thread: ThreadId, words: &str) {
        self.board.puts_back(&Of::Thread(thread), words);
        self.tell_back(&Of::Thread(thread), words);
    }

    fn tell_back(&self, of: &Of, words: &str) {
        self.tell(json!({"heard": "put_back", "key": of.key(), "words": words}));
    }

    fn tell_taken(&self, of: &Of, words: &str) {
        self.tell(json!({"heard": "take", "key": of.key(), "words": words}));
        self.tell_attached(of);
    }

    fn answered(&mut self, answer: &Answer) {
        let thread = answer.thread;
        self.tell(json!({"heard": "answered", "thread": thread}));
        let id = self.outside.remove(&answer.question);
        self.reply(id, Ok(Value::Null));
    }

    fn not_answered(&mut self, answer: &Answer, Problem { what, why, .. }: &Problem) {
        if let Some(words) = &answer.typed {
            self.tell_back(&Of::Thread(answer.thread), words);
        }
        let id = self.outside.remove(&answer.question);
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
            return self.send_from_outside(answer, false);
        }
        self.wakes();
        self.put_back(answer.thread, &answer.text);
        self.answered_early.push(answer);
    }

    fn send_answered_early(&mut self) {
        for answer in std::mem::take(&mut self.answered_early) {
            let of = Of::Thread(answer.thread);
            match self.board.drafts().typed(&of, &answer.text) {
                None => self.reply(answer.id, Ok(Value::Null)),
                Some(_) => self.send_from_outside(answer, true),
            }
        }
    }

    fn send_from_outside(&mut self, answer: FromOutside, is_in_the_composer: bool) {
        let FromOutside {
            id,
            thread,
            question,
            text,
        } = answer;
        let listed = self.board.index.threads.get(&thread);
        let asks = listed.and_then(|it| it.summary.question);
        let Some(question) = question.filter(|it| asks == Some(*it)) else {
            if !is_in_the_composer {
                self.put_back(thread, &text);
            }
            let why = "Nothing is waiting for that answer, so it's in the composer";
            return self.reply(id, Err(why.into()));
        };
        let asked = AnswerQuestion {
            thread,
            question,
            answer: text.clone(),
        };
        let of = Of::Thread(thread);
        let typed = Wrote {
            text: text.clone(),
            of: is_in_the_composer.then(|| of.clone()),
        };
        if !self.board.answer(asked, Some(typed)) {
            if !is_in_the_composer {
                self.put_back(thread, &text);
            }
            let why = "Another answer is on its way, so this one is in the composer";
            return self.reply(id, Err(why.into()));
        }
        if is_in_the_composer {
            self.tell_taken(&of, &text);
        }
        self.outside.extend(id.map(|id| (question, id)));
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

    async fn run(
        mut self,
        mut asks: UnboundedReceiver<Asked>,
        mut done: UnboundedReceiver<Done>,
        mut happened: UnboundedReceiver<Happened>,
        mut came: UnboundedReceiver<Came>,
    ) {
        self.tell_drafts();
        self.resume();
        self.tell_lock();
        self.tell_standing();
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        let mut used = tokio::time::interval(A_MINUTE);
        used.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let locks = after(self.lock.locks_in(Moment::now()));
            let settles = after(self.here.says_in(Instant::now()));
            tokio::select! {
                asked = asks.recv() => match asked {
                    Some(asked) => self.ask(asked),
                    None => return,
                },
                Some(finished) = done.recv() => self.finished(finished),
                Some(it) = happened.recv() => self.happened(it),
                Some(told) = next(self.news.as_mut()) => self.told(told),
                (thread, heard) = self.screens.news() => match heard {
                    Ok(open) => self.has_open(thread, open),
                    Err(error) => {
                        self.screens.failed(&error);
                        self.dirty = true;
                    }
                },
                Some(it) = came.recv() => self.page.came(it, &self.board),
                it = comes(self.large.as_mut()) => self.came_for_the_panel(it),
                _ = tick.tick(), if self.dirty => self.flush(),
                _ = used.tick(), if self.in_front => self.a_minute_passes(),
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

    fn follows_the_browser(&mut self) {
        let Some(connector) = self.in_browser else {
            return;
        };
        if !self
            .board
            .is_doing(|its: &SignsIn| its.connector == connector)
        {
            self.in_browser = None;
            self.dirty = true;
            self.tell(json!({"heard": "sign_in_page", "url": null}));
        }
    }

    fn settle(&mut self) {
        self.follows_the_browser();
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
        let is_looked_at = self.is_looked_at();
        self.was_seen |= is_looked_at;
        let is_seen = is_looked_at && !self.covered;
        let now = Instant::now();
        self.here.shows(self.page.thread().filter(|_| is_seen), now);
        if let Some(thread) = self.here.says(now) {
            self.last.is_used(now_ms());
            self.board.says(SayHere {
                thread: Some(thread),
            });
        }
    }

    fn chooses(&mut self, thread: Option<ThreadId>) {
        (self.chose_ms, self.returning, self.brings) = (Some(now_ms()), None, None);
        if let Some(thread) = thread {
            self.here.chooses(thread);
        }
    }

    fn is_written_in(&mut self, thread: ThreadId) {
        self.here.is_written_in(thread);
        self.returning = None;
    }

    fn comes_back(&mut self) {
        self.here.comes_back();
        let chose = self.chose_ms;
        let has_chosen = chose.is_some_and(|at_ms| !is_a_while_ago(at_ms, now_ms()));
        if has_chosen || self.returning.is_some() {
            return;
        }
        let left = self.last.left();
        self.returning = left.and_then(|left| Returning::after(left, now_ms()));
        if self.returning.is_some() {
            self.news = None;
        }
    }

    fn goes_away(&mut self) {
        if !std::mem::take(&mut self.was_seen) {
            return;
        }
        (self.chose_ms, self.returning) = (None, None);
        if self.mock.is_none() {
            let (index, open) = (&self.board.index, self.page.thread());
            self.last.leaves(index, open, self.covered, now_ms());
        }
    }

    fn finds_your_place(&mut self) {
        let is_ready = self.is_looked_at() && self.is_placed;
        let Some(own) = self.own().filter(|_| is_ready) else {
            return;
        };
        let (from, now) = (self.page.thread(), Instant::now());
        let to = Returning::goes_to(&mut self.returning, &self.board, own, from, now);
        let Some(to) = to else { return };
        let (thread, project) = match to {
            Place::Thread(thread) => (Some(thread), None),
            Place::New(project) => (None, Some(project)),
        };
        self.brings = thread;
        self.tell(json!({"heard": "went_on", "thread": thread, "project": project, "from": from}));
    }

    fn flush(&mut self) {
        self.dirty = false;
        if self.board.waiting() != self.told_outbox {
            self.tell_standing();
        }
        let Some(own) = self.own() else { return };
        self.sees_panel();
        self.read_open();
        self.board.has_changed();
        if let Some(history) = &mut self.history {
            history.follow(&self.board, now_ms());
            if self.in_front && !self.lock.is_locked(Moment::now()) {
                history.is_drawn();
            }
        }
        let showing = sidebar::Showing {
            open: self.page.thread(),
            unsent: self.board.not_sent(),
            folded_threads: self.folded.threads().clone(),
            ..sidebar::Showing::default()
        };
        let view = view::build(
            &self.board,
            own,
            &showing,
            self.history.as_ref(),
            self.in_browser,
            self.has_synced,
            &self.last,
        );
        self.tell(view);
        let starting = self.starting.news(&self.board.index);
        let models = self.models.news(&self.board.index);
        for said in starting.into_iter().chain(models) {
            self.tell(said);
        }
        let is_looked_at = self.is_looked_at();
        if let Some(usage) = &self.usage {
            let said = usage::said(&self.board.index, &usage.seen(is_looked_at), now_ms());
            self.tell(said);
        }
        if let Some(load) = &self.load {
            let (device, as_of) = (load.of().device, self.board.as_of());
            let index = &self.board.index;
            let said = load::said(index, device, &load.seen(is_looked_at), as_of, now_ms());
            self.tell(said);
        }
        if let Some(said) = self.keys.news(&self.board, is_looked_at, now_ms()) {
            self.tell(said);
        }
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
        let large = self.large.as_ref().map(|large| {
            let At { seq, index } = large.its.thing;
            (large.its.thread, Key::Block { seq, index })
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
            tokio::time::sleep(SLOW).await;
            let _ = done.send(Done::Waited);
        });
    }

    fn open_thing(&mut self, opens: OpensThing) {
        let OpensThing { thread, thing } = opens;
        let known = (self.page.thread() == Some(thread))
            .then(|| self.page.event_at(thing.seq))
            .flatten();
        let to = ToApp {
            ear: self.ear.clone(),
            of: Some(thing),
        };
        let page = page(to, self.copies.clone());
        self.large = Large::new(&self.board, opens, known, page);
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
        let is_seen = self.is_looked_at() && !self.covered && self.standing == Standing::Online;
        let open = self.page.thread().filter(|_| is_seen);
        if let Some(thread) = open.filter(|thread| self.left_unread != Some(*thread)) {
            self.board.read(thread);
        }
    }

    fn a_minute_passes(&mut self) {
        self.say_its_used();
        self.dirty |= self.board.as_of().is_some() || self.panel.lists().is_some();
    }

    fn say_its_used(&self) {
        if self.is_looked_at() {
            self.board.says(SayHere::default());
        }
    }

    fn say_what_rings(&self) {
        if let Some(on) = self.may_notify {
            self.board.says(SayWhatRings {
                needs_you: on,
                finished: on,
            });
        }
    }

    fn send_push_registration(&self) {
        if let Some(push) = self.push.clone() {
            self.board.says(RegisterPush { push });
        }
    }

    fn looks_again(&mut self) {
        if let Some(usage) = &self.usage {
            usage.asks_again();
        }
        if let Some(load) = &self.load {
            load.asks_again();
        }
        self.keys.looks_again();
        self.dirty = true;
    }

    fn resume(&mut self) {
        if let Some(paired) = paired_with(&self.home).filter(|_| key_file(&self.home).exists()) {
            self.connect(paired);
        }
    }

    fn save(&self, paired: &Paired) {
        if self.mock.is_some() {
            return;
        }
        let text = serde_json::to_vec_pretty(paired).map_err(io::Error::other);
        let kept = text.and_then(|text| replace_private(&paired_file(&self.home), &text));
        if let Err(error) = kept {
            meh_telemetry::report!(error, "couldn't keep where the gateway is");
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
        self.outside.clear();
        (self.here, self.returning, self.brings) = (Here::default(), None, None);
        (self.is_placed, self.chose_ms) = (false, None);
        (self.signs_in_to, self.in_browser) = (None, None);
        self.agent_sign_in = None;
        self.offers = Offers::default();
        self.history = None;
        (self.panel, self.large) = (Panel::default(), None);
        self.told_new = None;
        self.savings.forgets();
        self.tell(self.savings.said());
        let locked = std::mem::take(&mut self.asked_while_locked).into_iter();
        let early = std::mem::take(&mut self.answered_early).into_iter();
        let ids = locked.map(|it| it.id).chain(early.map(|it| it.id));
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
        self.lock = Lock::memory();
        self.folded = Folded::default();
        self.last = Last::default();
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
        let stores = match stores_in(&self.home) {
            Ok(stores) => stores,
            Err(error) => return self.reply(id, Err(error.to_string())),
        };
        self.board.swap_stores(stores);
        self.copies.moves_to(self.board.local());
        self.lock = Lock::load(lock::file(&self.home));
        self.folded = Folded::load(folded::file(&self.home));
        self.last = Last::load(last::file(&self.home));
        self.tell_drafts();
        self.set_standing(Standing::Unpaired);
        self.resume();
        self.reply(id, Ok(Value::Null));
    }

    fn connect(&mut self, paired: Paired) {
        self.news = None;
        self.page.close();
        self.has_synced = false;
        let key = match DeviceKey::load_or_create(&key_file(&self.home)) {
            Ok(key) => key,
            Err(error) => return self.set_standing(Standing::Offline(error.to_string())),
        };
        match Link::new(paired, key, self.runtime.clone()) {
            Ok(link) => {
                self.news = Some(link.follow());
                self.board.connects(link);
                self.board.recalls();
                self.dirty = true;
                self.set_standing(Standing::Connecting);
            }
            Err(error) => self.set_standing(Standing::Offline(words(&error))),
        }
    }

    fn told(&mut self, told: Told) {
        if !matches!(told, Told::Reached | Told::News(_)) {
            self.board.is_cut_off();
            self.dirty = true;
            if let Some(its) = &mut self.agent_sign_in {
                its.is_cut_off();
            }
        }
        match told {
            Told::Reached => {
                self.last_heard_ms = Some(now_ms());
                self.board.reaches();
                if let Standing::Connecting | Standing::Offline(_) | Standing::Suspended =
                    self.standing
                {
                    self.set_standing(match self.board.knows_a_list() {
                        true => Standing::Online,
                        false => Standing::Connecting,
                    });
                }
                self.dirty = true;
            }
            Told::News(news) => {
                self.last_heard_ms = Some(now_ms());
                match &news {
                    News::All { .. } => {
                        self.has_synced = true;
                        if let Some(returning) = &mut self.returning {
                            returning.has_a_fresh_list();
                        }
                        self.set_standing(Standing::Online);
                    }
                    News::Alert {
                        why, text, threads, ..
                    } if threads.len() > 1 => {
                        if self.dirty || self.board.has_changed() {
                            self.flush();
                        }
                        let title = notifications::many_finished(threads.len());
                        self.tell(json!({"heard": "alert", "threads": threads, "why": why, "text": text, "title": title, "question": null, "choices": []}));
                    }
                    News::Alert {
                        thread, why, text, ..
                    } => {
                        if self.dirty || self.board.has_changed() {
                            self.flush();
                        }
                        let index = &self.board.index;
                        let title = meh_client::title_and_where(index, *thread);
                        let listed = index.threads.get(thread);
                        let needs = listed.and_then(|listed| listed.status.needs);
                        let asks = listed.filter(|_| needs == Some(Needs::Answer));
                        let asks = asks.map(|listed| &listed.summary);
                        let question = asks.and_then(|asks| asks.question);
                        let choices = asks.map_or(&[][..], |asks| &asks.choices);
                        self.tell(json!({"heard": "alert", "threads": [thread], "why": why, "text": text, "title": title, "question": question, "choices": choices}));
                    }
                    News::SignInAlert { to } => {
                        if self.dirty || self.board.has_changed() {
                            self.flush();
                        }
                        let row = meh_client::sign_ins::row(&self.board.index, *to);
                        if let Some(row) = row {
                            let to = sign_ins::id(*to);
                            self.tell(
                                json!({"heard": "sign_in_alert", "to": to, "title": row.words()}),
                            );
                        }
                    }
                    _ => {}
                }
                let learns = matches!(news, News::All { .. } | News::State { .. });
                let is_back = matches!(news, News::All { .. });
                self.board.hears(news);
                self.follow_agent_sign_in();
                self.keep_up_with_skills();
                if learns {
                    self.follow_diagnostics();
                }
                if is_back {
                    self.say_what_rings();
                    self.send_push_registration();
                    self.copies.is_back();
                    self.panel.tries_pictures_again();
                    self.send_answered_early();
                    if let Some(to) = self.signs_in_to.take() {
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
                self.forgets_older_drafts();
                self.board.was_refused();
                self.copies.forget();
                self.handed.forgets();
                (self.panel, self.large) = (Panel::default(), None);
                self.told_new = None;
                self.tell_drafts();
                self.set_standing(Standing::Removed(why));
            }
            Told::Suspended(_) if self.standing == Standing::Suspended => {}
            Told::Suspended(_) => {
                self.board.forgets_what_it_knew();
                self.copies.forget();
                self.handed.forgets();
                self.told_new = None;
                self.set_standing(Standing::Suspended);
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
            Done::Attached(id, of, kept) => {
                let kept = kept.map(|file| {
                    self.board.attaches(&of, file);
                    self.tell_attached(&of);
                    Value::Null
                });
                self.reply(id, kept);
            }
            Done::Paired(Ok(paired), id) => {
                let (paired, key) = *paired;
                self.board.forgets_what_it_knew();
                if let Err(error) = key.replace(&key_file(&self.home)) {
                    return self.reply(id, Err(format!("Couldn't keep this phone's key: {error}")));
                }
                self.save(&paired);
                self.board.starts_over();
                if older_drafts::file(&self.home).exists()
                    && let Ok(stores) = stores_in(&self.home)
                {
                    self.board.swap_stores(stores);
                    self.copies.moves_to(self.board.local());
                    self.tell_drafts();
                }
                self.leaves_its_gateway();
                self.connect(paired.clone());
                self.reply(id, Ok(json!({"gateway": paired.gateway_name})));
            }
            Done::Paired(Err(error), id) => self.reply(id, Err(error)),
            Done::Titles(typed, Ok(found)) => {
                if self.looking.words() == typed.trim() {
                    self.looking.found_titles(found);
                    self.tell_found(&typed);
                }
            }
            Done::Titles(_, Err(error)) => {
                tracing::warn!("exception.message" = %error, "the gateway didn't search titles");
            }
            Done::AgentSignInBegan(profile, None) => {
                if let Some(its) = self.agent_sign_in_of(profile) {
                    its.fails(ISNT_OPEN.to_owned());
                    self.tell_agent_sign_in();
                }
            }
            Done::AgentSignInBegan(profile, Some(began)) => {
                let Some(its) = self.agent_sign_in_of(profile) else {
                    if let Ok(run) = began {
                        let run = *run;
                        self.board
                            .ends_agent_sign_in(EndAgentSignIn { profile, run });
                    }
                    return;
                };
                match began {
                    Ok(run) => {
                        its.has_begun(*run);
                        self.follow_agent_sign_in();
                    }
                    Err(why) => {
                        its.fails(why.words());
                        self.tell_agent_sign_in();
                    }
                }
            }
            Done::CodeSent(profile, id, sent) => {
                if !matches!(sent, Some(Ok(_)))
                    && let Some(its) = self.agent_sign_in_of(profile)
                {
                    its.couldnt_send();
                    self.tell_agent_sign_in();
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
                self.leaves_its_gateway();
                self.forgets_older_drafts();
                self.board.forgets();
                self.lock.forget();
                self.folded.forget();
                self.last.forget();
                self.tell_drafts();
                let _ = std::fs::remove_file(paired_file(&self.home));
                let _ = std::fs::remove_file(key_file(&self.home));
                if let Err(error) = reporting::forget(&self.home) {
                    meh_telemetry::report!(error, "couldn't forget the diagnostics setting");
                }
                self.set_standing(Standing::Unpaired);
                self.reply(id, Ok(Value::Null));
            }
        }
    }

    fn sign_in(&mut self, to: SignInTo) {
        if !self.has_synced {
            self.signs_in_to = Some(to);
            return;
        }
        if !self.manages() {
            return self.says_trouble(DOESNT_MANAGE);
        }
        match sign_ins::goes(&self.board.index, to) {
            None => {}
            Some(Goes::Asks { profile, device }) => self.asks_to_sign_in(profile, device, None),
            Some(Goes::ToItsPage(connector)) => self.opens_its_page(connector),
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
        let index = &self.board.index;
        let its = index.state.profiles.get(&profile);
        let is_set_up_there = |its: &&Profile| matches!(its.account, Account::OnDevice { .. });
        if let Some((its, device)) = its.filter(is_set_up_there).zip(device) {
            return self.looks_on(device, (profile, its));
        }
        self.tell(json!({
            "heard": "sign_in",
            "profile": profiles::listed_as(&index.state, profile),
            "device": device,
            "habitat": habitat,
        }));
    }

    fn looks_on(&self, device: DeviceId, (id, its): (ProfileId, &Profile)) {
        let Some(link) = &self.board.link else {
            return;
        };
        let asked = link.ask(GetAccounts { device });
        let not_yet = meh_client::sign_ins::not_set_up(&self.board.index, its, device);
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let why = match asked.await {
                Ok(found) if meh_client::sign_ins::is_set_up(id, &found) => return,
                Ok(_) => not_yet,
                Err(error) => words(&error),
            };
            ear(json!({"heard": "trouble", "text": why}).to_string());
        });
    }

    fn starts_agent_sign_in(&mut self, asked: SignInToAgent) {
        let profile = asked.profile;
        self.agent_sign_in = Some(AgentSignIn::new(profile, asked.harness));
        self.tell_agent_sign_in();
        self.does_then(asked, move |began| Done::AgentSignInBegan(profile, began));
    }

    fn starts_chatgpt_sign_in(&mut self, id: Option<u64>, profile: Option<ProfileId>, door: Door) {
        let is_it = |its: &StartChatGptSignIn| its.profile == profile;
        let (doing, door) = match self.board.doing(is_it) {
            Some(doing) => (doing, None),
            None => {
                let redirect = door.redirect();
                let starts = StartChatGptSignIn { redirect, profile };
                (self.board.does(starts), Some(door))
            }
        };
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let started = doing.ended().await;
            doing.is_heard();
            let page = match started {
                Some(Ok(started)) => started.url.clone(),
                Some(Err(why)) => return ear(answer_to(id, Err(why.words())).to_string()),
                None => return ear(answer_to(id, Err(ISNT_OPEN.to_owned())).to_string()),
            };
            ear(answer_to(id, Ok(json!({"url": page}))).to_string());
            let Some(door) = door else { return };
            let back = tokio::time::timeout(WAITS_FOR_THE_BROWSER, door.answer_to(&page));
            if let Ok(Ok(back)) = back.await {
                ear(json!({"heard": "chatgpt_callback", "back": back}).to_string());
            }
        });
    }

    fn agent_sign_in_of(&mut self, profile: ProfileId) -> Option<&mut AgentSignIn> {
        let its = self.agent_sign_in.as_mut();
        its.filter(|its| its.profile == profile)
    }

    fn follow_agent_sign_in(&mut self) {
        let its = self.agent_sign_in.as_mut();
        if its.is_some_and(|its| its.moves_on(&self.board.index)) {
            self.tell_agent_sign_in();
        }
    }

    fn tell_agent_sign_in(&mut self) {
        let Some(its) = &self.agent_sign_in else {
            return;
        };
        let refused = its.refused_the_code(&self.board.index.state);
        let refused = refused.map(|why| format!("{why} Open the page again to get a new one."));
        let mut said = json!(its.is());
        (said["heard"], said["refused"]) = (json!("agent_sign_in"), json!(refused));
        self.tell(said);
        if its.is().is_over() {
            self.agent_sign_in = None;
        }
    }

    fn opens_its_page(&mut self, connector: shared::Whose) {
        self.board.stops(|its: &SignsIn| its.connector != connector);
        let is_it = |its: &SignsIn| its.connector == connector;
        if let Some(url) = self.board.page_of(is_it).map(str::to_owned) {
            self.tell(json!({"heard": "sign_in_page", "url": url}));
        }
        let name = None;
        drop(self.board.does(SignsIn { connector, name }));
        self.in_browser = Some(connector);
        self.dirty = true;
    }

    fn keep_up_with_skills(&mut self) {
        if let Some(there) = self.offers.keeps_up(&self.board) {
            self.offers.knows(there);
            self.tell(json!({"heard": "skills"}));
        }
    }

    fn asking<T: serde::Serialize + Send + 'static>(
        &self,
        id: Option<u64>,
        asked: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) {
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let said = match asked.await {
                Ok(value) => json!({"heard": "reply", "id": id, "ok": value}),
                Err(error) => json!({"heard": "reply", "id": id, "error": words(&error)}),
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
                WhileLocked::Waits => return self.asked_while_locked.push(Asked { id, ask }),
                WhileLocked::IsRefused if id.is_none() => return,
                WhileLocked::IsRefused => return self.reply(id, Err("meh is locked".into())),
            }
        }
        match ask {
            Ask::Lock => {
                self.lock.lock();
                return self.reply(id, Ok(Value::Null));
            }
            Ask::Unlock => {
                self.unlock();
                return self.reply(id, Ok(Value::Null));
            }
            Ask::ChooseLock { on } => {
                let chosen = self.lock.choose(on);
                self.tell_lock();
                let chosen = chosen.map_err(|error| format!("Couldn't keep that: {error}"));
                return self.reply(id, chosen.map(|()| Value::Null));
            }
            _ => {}
        }
        if let Ask::Mock { scenario, instant } = ask {
            return self.enter_mock(id, scenario, instant);
        }
        if let Ask::Pair {
            link,
            code,
            name,
            model,
        } = ask
        {
            return self.pair(id, &link, &code, name_to_pair_with(name, &model));
        }
        if let Ask::Theme { theme, dark } = ask {
            self.look = Look::of(theme, dark);
            self.dirty = true;
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::PageSaid { said, of } = ask {
            return match of {
                Some(thing) => self.panels_page_said(thing, said),
                None => self.page_said(said),
            };
        }
        if let Ask::Draft { key, text, set } = ask {
            let of = Of::keyed(&key).filter(|_| set == self.drafts_set);
            if let Some(of) = of {
                let is_new = self.board.drafts().text(&of) != text;
                if let Of::Thread(thread) = of
                    && is_new
                {
                    self.is_written_in(thread);
                }
                self.board.types(&of, &text);
            }
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::Attach {
            key,
            name,
            path,
            set,
        } = ask
        {
            if set != self.drafts_set {
                let _ = std::fs::remove_file(path);
                return self.reply(id, Ok(Value::Null));
            }
            return match Of::keyed(&key) {
                Some(of) => self.attach(id, of, name, Brings::File(path)),
                None => self.reply(id, Err("That thread isn't there any more".into())),
            };
        }
        if let Ask::Detach { key, file } = ask {
            if let Some(of) = Of::keyed(&key) {
                self.board.detaches(&of, file);
                self.tell_attached(&of);
            }
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::InBack = ask {
            self.board.drafts().flush();
            self.goes_away();
            self.in_front = false;
            self.lock.leaves(Moment::now());
            self.screens.looks_away();
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::MayNotify { on } = ask {
            if self.may_notify.replace(on) != Some(on) {
                self.say_what_rings();
            }
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::RegisterPush { push } = ask {
            if self.push.as_ref() != Some(&push) {
                self.push = Some(push);
                self.send_push_registration();
            }
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::FallsAsleep = ask {
            if !self.in_front {
                (self.news, self.returning) = (None, None);
                self.board.local().flush();
            }
            return self.reply(id, Ok(Value::Null));
        }
        if matches!(ask, Ask::LookAgain) {
            if let Some(link) = &self.board.link {
                link.look_again();
                self.news.get_or_insert_with(|| link.follow());
            }
            self.board.send_what_waits();
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::Zone { name, is_24_hour } = ask {
            if let Some(on) = is_24_hour {
                words::use_24_hour(on);
                self.dirty = true;
            }
            let zone = TimeZone::get(&name).map_err(|error| error.to_string());
            let told = zone.map(|zone| {
                words::use_zone(zone);
                self.dirty = true;
                Value::Null
            });
            return self.reply(id, told);
        }
        if let Ask::Covered { on } = ask {
            (self.covered, self.dirty) = (on, true);
            self.left_unread = None;
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::Chose { thread } = ask {
            self.chooses(thread);
            return self.reply(id, Ok(Value::Null));
        }
        if matches!(ask, Ask::InFront) {
            if !self.in_front {
                self.comes_back();
            }
            self.wakes();
            (self.in_front, self.dirty) = (true, true);
            self.lock.is_back(Moment::now());
            self.tell_lock();
            self.looks_again();
            self.say_its_used();
            return self.reply(id, Ok(Value::Null));
        }
        if matches!(ask, Ask::Leaving) {
            self.board.finish_keeping();
            let ear = self.ear.clone();
            meh_telemetry::blocking(move || {
                meh_telemetry::leaving();
                ear(json!({"heard": "reply", "id": id, "ok": null}).to_string());
            });
            return;
        }
        let Some(link) = self.board.link.clone() else {
            return self.reply(id, Err("This phone isn't paired with a gateway yet".into()));
        };
        match ask {
            Ask::Pair { .. }
            | Ask::Mock { .. }
            | Ask::InFront
            | Ask::InBack
            | Ask::MayNotify { .. }
            | Ask::RegisterPush { .. }
            | Ask::FallsAsleep
            | Ask::LookAgain
            | Ask::Zone { .. }
            | Ask::Covered { .. }
            | Ask::Chose { .. }
            | Ask::Leaving
            | Ask::Lock
            | Ask::Unlock
            | Ask::ChooseLock { .. }
            | Ask::Theme { .. }
            | Ask::PageSaid { .. }
            | Ask::Draft { .. }
            | Ask::Attach { .. }
            | Ask::Detach { .. } => {}
            Ask::Forget => {
                if self.mock.is_some() {
                    return self.exit_mock(id);
                }
                let (paired, done) = (link.paired().clone(), self.done.clone());
                let key = DeviceKey::load_or_create(&key_file(&self.home));
                self.runtime.spawn(async move {
                    if let Ok(key) = key {
                        let gone = tokio::time::timeout(
                            Duration::from_secs(5),
                            forget_this_app(paired, key),
                        );
                        let _ = gone.await;
                    }
                    let _ = done.send(Done::Forgot(id));
                });
            }
            Ask::Open { thread } => {
                self.left_unread = None;
                let is_brought = self.brings.take() == Some(thread);
                let is_new = self.page.thread() != Some(thread);
                let was_placed = std::mem::replace(&mut self.is_placed, true);
                if self.in_front && was_placed && is_new && !is_brought {
                    self.chooses(Some(thread));
                }
                self.page.open(&self.board, thread, None);
                self.waiting = None;
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::Close => {
                if self.in_front && self.page.thread().is_some() {
                    self.chooses(None);
                }
                self.is_placed = true;
                self.page.close();
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::Fold { thread } => {
                let turned = self.folded.turn(thread);
                self.dirty = true;
                let turned = turned.map_err(|error| format!("Couldn't keep that: {error}"));
                self.reply(id, turned.map(|()| Value::Null));
            }
            Ask::OpenLink { url } => {
                self.open_link(&url);
                self.reply(id, Ok(Value::Null));
            }
            Ask::CopyMessage => {
                self.page.copy_message();
                self.reply(id, Ok(Value::Null));
            }
            Ask::Dismiss => {
                self.page.dismiss();
                self.reply(id, Ok(Value::Null));
            }
            Ask::Say {
                thread,
                text,
                files,
            } => self.say(id, thread, &text, &files),
            Ask::Start {
                project,
                text,
                files,
            } => self.start(id, project, &text, &files),
            Ask::Tell { thread, command } => {
                self.does(thread, command);
                self.reply(id, Ok(Value::Null));
            }
            Ask::Compose { project } => {
                self.starting.go_to(&self.board.index, project);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::Pick { pick } => {
                self.starting.pick(&self.board.index, pick);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::FindChoices { list, typed } => {
                let found = self.starting.find(&self.board.index, &list, &typed);
                self.reply(id, Ok(json!(found)));
            }
            Ask::Answer {
                thread,
                question,
                text,
            } => self.answer_from_outside(FromOutside {
                id,
                thread,
                question,
                text,
            }),
            Ask::Served { path, of } => self.serves(id, of, &path),
            Ask::Frame { path, of } => self.frame(id, of, &path),
            Ask::Jump { typed } => {
                self.jump(&link, typed);
                self.reply(id, Ok(Value::Null));
            }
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
                self.reply(id, Ok(menu));
            }
            Ask::ReviewSkill { skill } => {
                let asked = link.ask(skill.reads());
                self.asking(id, async move {
                    let is = asked.await?;
                    Ok(skills::review(&skill, &is))
                });
            }
            Ask::TurnSkillOn { skill, sum } => {
                self.acts(id, skill.turns_on(sum), |_| Value::Null);
            }
            Ask::LeaveSkillOff { skill } => {
                self.acts(id, skill.turns_off(), |_| Value::Null);
            }
            Ask::Usage { by, on } => {
                let _ = match on {
                    true => self.usage_shown.insert(by),
                    false => self.usage_shown.remove(&by),
                };
                if self.usage_shown.is_empty() {
                    self.usage = None;
                } else if self.usage.is_none() {
                    self.usage = Some(self.board.shows(EachDayKept));
                }
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::DeviceLoad { device } => {
                self.load = device.map(|device| self.board.shows(GetLoad { device }));
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::LookAtKey { key } => {
                self.keys.looks_at(&self.board, key);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::TurnKeyAgent {
                key,
                harness,
                on,
                sure,
            } => {
                let (changes, asks) = keys::turning(&self.board.index, key, &harness, on);
                let asks = asks.filter(|_| !sure);
                if asks.is_none() {
                    for change in changes {
                        self.board.change(change);
                    }
                }
                self.reply(id, Ok(asks.unwrap_or(Value::Null)));
            }
            Ask::TurnKeyModels { key, models, on } => {
                self.board.change(Change::KeyModels { key, models, on });
                self.reply(id, Ok(Value::Null));
            }
            Ask::SeeNotifications => {
                self.board.see_notifications();
                self.reply(id, Ok(Value::Null));
            }
            Ask::SignIn { to } => {
                if let Some(to) = sign_ins::named(&to) {
                    self.sign_in(to);
                }
                self.reply(id, Ok(Value::Null));
            }
            Ask::StopSignIn => {
                self.in_browser = None;
                self.board.stops(|_: &SignsIn| true);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::PutOff { key } => {
                let own = self.own();
                let whats = own.map(|own| todos::whats(&self.board.index, own, &key));
                for what in whats.unwrap_or_default() {
                    self.board.put_off(what);
                }
                self.reply(id, Ok(Value::Null));
            }
            Ask::ReadNotifications { ids } => {
                self.board.read_notifications(ids, self.history.as_ref());
                self.reply(id, Ok(Value::Null));
            }
            Ask::ClearNotifications { ids } => {
                self.board.clear_notifications(ids);
                self.reply(id, Ok(Value::Null));
            }
            Ask::TurnSecurity { entry } => {
                let turned = self.history.as_mut().map(|all| all.turns(&entry));
                if turned.unwrap_or_default() {
                    let history = self.history.as_ref();
                    self.board.read_notifications(vec![entry], history);
                }
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::History { on, security } => {
                self.history = on.then(|| History::of(security));
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::OlderHistory => {
                if let Some(history) = &mut self.history {
                    history.reach_back();
                }
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::RenameProfile { profile, name } => {
                self.board.change(RenameProfile { profile, name });
                self.reply(id, Ok(Value::Null));
            }
            Ask::GroupProfile { profile, group } => {
                self.board.change(GroupProfile { profile, group });
                self.reply(id, Ok(Value::Null));
            }
            Ask::RemoveProfile { profile } => {
                self.board.change(RemoveProfile { profile });
                self.reply(id, Ok(Value::Null));
            }
            Ask::GetAccounts { device } => {
                let device_name = view::device_name(&self.board.index, device);
                let state = self.board.index.state.clone();
                let asked = link.ask(GetAccounts { device });
                self.asking(id, async move {
                    let found = asked.await?;
                    Ok(json!({"accounts": profiles::found_accounts(&state, found, &device_name)}))
                });
            }
            Ask::InstallAgent { device, harness } => {
                let Ok(harness) = harness.parse::<Harness>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                let asked = InstallAgent {
                    device,
                    harness,
                    again: false,
                };
                self.acts(id, asked, |_| Value::Null);
            }
            Ask::CheckAgent { harness } => {
                let Ok(harness) = harness.parse::<Harness>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                self.acts(id, CheckAgent { agent: harness }, |_| Value::Null);
            }
            Ask::UpdateAgent { harness } => {
                let Ok(harness) = harness.parse::<Harness>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                self.acts(id, UpdateAgent { agent: harness }, |_| Value::Null);
            }
            Ask::AddFoundProfile {
                harness,
                account,
                group,
            } => {
                let Ok(harness) = harness.parse::<Harness>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                let adds = AddProfile {
                    id: ProfileId::made_at(now_ms()),
                    group,
                    from: ProfileSource::Found { harness, account },
                };
                self.acts(id, adds, |profile| json!({"profile": profile}));
            }
            Ask::AddKeyProfile {
                device,
                harness,
                key,
                profile,
                group,
            } => {
                let Ok(harness) = harness.parse::<Harness>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                let adds = AddProfile {
                    id: profile.unwrap_or_else(|| ProfileId::made_at(now_ms())),
                    group,
                    from: ProfileSource::Key {
                        device,
                        harness,
                        key: Hidden(key),
                    },
                };
                self.acts(id, adds, |profile| json!({"profile": profile}));
            }
            Ask::AddProviderProfile {
                provider,
                key,
                name,
                agents,
                profile,
                group,
            } => {
                let agents = agents.iter().map(|agent| agent.parse::<Harness>());
                let Ok(agents) = agents.collect::<Result<_, _>>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                let from = ProfileSource::Provider {
                    provider,
                    key: Hidden(key),
                    name,
                    agents,
                };
                let adds = AddProfile {
                    id: profile.unwrap_or_else(|| ProfileId::made_at(now_ms())),
                    group,
                    from,
                };
                self.acts(id, adds, |profile| json!({"profile": profile}));
            }
            Ask::AddCloudProfile {
                device,
                project,
                location,
                profile,
                group,
            } => {
                let location = location.trim().to_owned();
                let location = if location.is_empty() {
                    "global".to_owned()
                } else {
                    location
                };
                let adds = AddProfile {
                    id: profile.unwrap_or_else(|| ProfileId::made_at(now_ms())),
                    group,
                    from: ProfileSource::Cloud {
                        device,
                        project: project.trim().to_owned(),
                        location,
                    },
                };
                self.acts(id, adds, |profile| json!({"profile": profile}));
            }
            Ask::StartAgentSignIn {
                device,
                harness,
                profile,
                group,
                habitat,
            } => {
                let Ok(harness) = harness.parse::<Harness>() else {
                    return self.reply(id, Err("not an agent meh knows".into()));
                };
                let profile = profile.unwrap_or_else(|| ProfileId::made_at(now_ms()));
                let asked = SignInToAgent {
                    profile,
                    device,
                    harness,
                    group,
                    habitat: habitat.and_then(|kind| {
                        meh_client::sign_ins::lacks(&self.board.index, kind, device, profile)
                    }),
                };
                self.starts_agent_sign_in(asked);
                self.reply(id, Ok(Value::Null));
            }
            Ask::SendAgentSignInCode { code } => {
                let its = self.agent_sign_in.as_mut();
                let Some(sends) = its.and_then(|its| its.sends(code)) else {
                    return self.reply(id, Err(ISNT_OPEN.into()));
                };
                let profile = sends.profile;
                self.does_then(sends, move |sent| Done::CodeSent(profile, id, sent));
                self.tell_agent_sign_in();
            }
            Ask::EndAgentSignIn => {
                if let Some(ending) = self.agent_sign_in.take().and_then(|its| its.ends()) {
                    self.board.ends_agent_sign_in(ending);
                }
                self.reply(id, Ok(Value::Null));
            }
            Ask::StartChatGptSignIn { profile } => {
                let done = self.done.clone();
                self.runtime.spawn(async move {
                    let door = Door::open().await.map_err(|error| error.to_string());
                    let _ = done.send(Done::DoorOpened(id, profile, door));
                });
            }
            Ask::FinishChatGptSignIn {
                back,
                device,
                profile,
                group,
            } => {
                let finishes = FinishChatGptSignIn {
                    back: Hidden(back),
                    device,
                    profile: profile.unwrap_or_else(|| ProfileId::made_at(now_ms())),
                    group,
                };
                self.acts(id, finishes, |profile| json!({"profile": profile}));
            }
            Ask::Look(now) => {
                self.panel.looks_at(now);
                self.panel.follows(&self.board, self.is_looked_at());
                self.tell_panel();
                self.reply(id, Ok(Value::Null));
            }
            Ask::LookAway => {
                self.panel.looks_away();
                self.reply(id, Ok(Value::Null));
            }
            Ask::List(now) => {
                if self.panel.lists() != Some(now.thread) {
                    self.draws_once_its_slow();
                }
                self.panel.overview.lists(now);
                self.panel.follows(&self.board, self.is_looked_at());
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::ListAway => {
                self.panel.overview.leaves();
                self.reply(id, Ok(Value::Null));
            }
            Ask::OpenThing(opens) => {
                self.open_thing(opens);
                self.reply(id, Ok(Value::Null));
            }
            Ask::CloseThing => {
                self.large = None;
                self.reply(id, Ok(Value::Null));
            }
            Ask::OpenPage { thread, url } => {
                self.open_link(&url);
                self.sees(thread, &Key::Page(url));
                self.reply(id, Ok(Value::Null));
            }
            Ask::Click(click) => self.clicks(id, click),
            Ask::Picture { thread, path } => {
                let mime = files::picture(&path);
                let (turns, done) = (self.panel.takes_turns(), self.done.clone());
                let handed = self.handed.to_a_panel.clone();
                self.asking(id, async move {
                    let _turn = turns.acquire_owned().await;
                    let linked = Linked { thread, path };
                    let whole = files::whole(&link, linked.clone()).await;
                    if whole.is_err() {
                        let _ = done.send(Done::PictureFailed(thread, linked.path));
                    }
                    let (_, bytes) = whole?;
                    let picture = meh_telemetry::blocking(move || handed.over(&bytes)).await;
                    let picture = picture.map_err(io::Error::other).flatten();
                    let picture = picture.map_err(|it| ClientError::GaveUp(it.to_string()))?;
                    Ok(json!({"picture": picture, "mime": mime}))
                });
            }
            Ask::SaveFile { thread, path } => {
                let started = self.saves(Linked { thread, path });
                self.reply(id, started.map(|()| Value::Null));
            }
            Ask::SaveThing(its) => {
                self.save_block(Some(its.thing), its.at());
                self.reply(id, Ok(Value::Null));
            }
            Ask::StopSaving { saving } => {
                self.savings.stops(saving);
                self.tell(self.savings.said());
                self.reply(id, Ok(Value::Null));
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
                self.reply(id, Ok(Value::Null));
            }
            Ask::Unwatch { watching } => {
                self.screens.unwatch(watching);
                self.reply(id, Ok(Value::Null));
            }
            Ask::UseScreen {
                thread,
                screen: ScreenRef { by, id: its },
                inputs,
            } => {
                let which = (thread, by, its);
                let inputs = self.screens.uses(&which, inputs);
                self.use_screen(which, inputs);
                self.reply(id, Ok(Value::Null));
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
                self.reply(id, Ok(Value::Null));
            }
            Ask::WriteNote { thread, text } => {
                self.board.types(&Of::note(thread), &text);
                self.reply(id, Ok(Value::Null));
            }
            Ask::SendNote { thread, text } => self.send_note(id, thread, &text),
        }
    }

    fn page_of(&self, of: Option<At>) -> Option<&Conversation<ToApp>> {
        let Some(thing) = of else {
            return Some(&self.page);
        };
        let large = self.large.as_ref().filter(|large| large.is(thing));
        large.map(|large| &large.page)
    }

    fn frame(&self, id: Option<u64>, of: Option<At>, path: &str) {
        let Some(page) = self.page_of(of) else {
            return self.reply(id, Err(ISNT_THERE.into()));
        };
        let (fence, ear) = (self.fence.clone(), self.ear.clone());
        let open_to = |domains: &[String]| {
            let fence = fence.lock().unwrap_or_else(PoisonError::into_inner);
            fence.open_to(domains);
        };
        page.serves().frame(path, open_to, move |found| {
            let page = found.map(|page| {
                let bytes = STANDARD.encode(page.html);
                json!({"policy": page.policy, "bytes": bytes})
            });
            ear(answer_to(id, page).to_string());
        });
    }

    fn serves(&self, id: Option<u64>, of: Option<At>, path: &str) {
        let Some(page) = self.page_of(of) else {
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

    fn jump(&mut self, link: &Link, typed: String) {
        self.looking.start(&typed);
        self.tell_found(&typed);
        let Some(titles) = Typed::read(&self.board.index, &typed).titles() else {
            return;
        };
        let (asked, done) = (link.ask(titles), self.done.clone());
        self.runtime.spawn(async move {
            let _ = done.send(Done::Titles(typed, asked.await));
        });
    }

    fn tell_found(&self, typed: &str) {
        let groups = view::found(&self.board.index, typed, &self.looking, now_ms());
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

    fn panels_page_said(&mut self, thing: At, said: Value) {
        let Some(large) = self.large.as_mut().filter(|large| large.is(thing)) else {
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
        let (at, event) = (At { seq, index }, self.page.event_at(seq));
        let block = event.as_ref().and_then(|it| frames::blocks(it).get(index));
        let row = block.map(|block| Row::thing(&Thing::shown(at, 0, block), str::to_owned));
        self.tell(json!({
            "heard": "open_panel",
            "thread": thread,
            "thing": at,
            "title": row.as_ref().map(|row| &row.tab.name),
            "about": row.as_ref().map(|row| &row.about),
        }));
    }

    fn wants(&mut self, thread: ThreadId, wants: Wants, of: Option<At>) {
        match wants {
            Wants::Unsent(changed) => self.unsent_changed(changed),
            Wants::Answers { typed, .. } => self.tell_taken(&Of::Thread(thread), &typed),
            Wants::Thread(thread) => self.go(thread),
            Wants::Link(url) => {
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
            Wants::Queues { goes } => self.tell(json!({"heard": "queues", "on": goes})),
            Wants::Place(_) => self.here.is_scrolled(Instant::now()),
            Wants::Pressed | Wants::Key { .. } => {
                self.here.is_used();
                self.returning = None;
            }
            Wants::Released(_) | Wants::Closable | Wants::System { .. } | Wants::Entered => {}
        }
    }

    fn go(&mut self, thread: ThreadId) {
        self.chooses(Some(thread));
        self.tell(json!({"heard": "go", "thread": thread}));
    }

    fn says_trouble(&self, words: &str) {
        self.tell(json!({"heard": "trouble", "text": words}));
    }

    fn copy_block(&self, of: Option<At>, at: BlockRef) {
        let page = self.page_of(of);
        let Some((block, asked)) = page.and_then(|page| page.copies_block(at)) else {
            return;
        };
        let (ear, handed) = (self.ear.clone(), self.handed.to_read_once.clone());
        self.runtime.spawn(async move {
            let bytes = asked.await;
            meh_telemetry::blocking(move || {
                let said = bytes.map_err(|error| words(&error)).and_then(|bytes| {
                    copied(&block, bytes, &handed).map_err(|error| error.to_string())
                });
                let trouble = |text| json!({"heard": "trouble", "text": text});
                ear(said.unwrap_or_else(trouble).to_string());
            });
        });
    }

    fn save_block(&mut self, of: Option<At>, at: BlockRef) {
        let page = self.page_of(of);
        let Some((name, asked)) = page.and_then(|page| page.saves_block(at)) else {
            return;
        };
        let (folder, done) = (self.savings.a_folder(), self.done.clone());
        self.runtime.spawn(async move {
            let kept = match asked.await {
                Ok(bytes) => savings::keeps(folder, &name, &bytes).map_err(|it| it.to_string()),
                Err(error) => Err(words(&error)),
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
            Opened::Text {
                path,
                line: Some(line),
            } => json!({FILE: path, "line": line}),
            Opened::Text { path, .. } | Opened::Picture { path, .. } => json!({FILE: path}),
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
        if self.is_locked() {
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
                self.left_unread = Some(thread);
                MarkUnread { thread }.into()
            }
            Does::Archive => {
                self.leave(thread);
                ArchiveThread { thread }.into()
            }
            Does::Restore => RestoreThread { thread }.into(),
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
        let Some(back) = self.board.takes_back(message) else {
            return;
        };
        self.starting.again(back.project, back.start);
        self.tell_back(&Of::New, &back.text);
        self.tell_attached(&Of::New);
        self.start_over(back.project);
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
        if files.is_empty() && asks {
            let replied = self.page.reply(&self.board, text);
            self.is_written_in(thread);
            return self.reply(id, replied.map(|()| json!({"answered": true})));
        }
        self.is_written_in(thread);
        let of = Of::Thread(thread);
        let written = match self.board.drafts().written(&of, text, files) {
            Ok(written) => written,
            Err(why) => return self.reply(id, Err(why)),
        };
        if self.page.write(&mut self.board, thread, written).is_none() {
            return self.reply(id, Err("That thread isn't there any more".into()));
        }
        self.tell_taken(&of, text);
        self.flush();
        self.reply(id, Ok(json!({"answered": false})));
    }

    fn start(&mut self, id: Option<u64>, project: ProjectId, text: &str, files: &[FileId]) {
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
        };
        let thread = start.id;
        self.starting = Starting::default();
        let started = self.page.start(&mut self.board, start, origin);
        if started.is_some() {
            self.tell_taken(&Of::New, text);
            self.flush();
        }
        self.reply(id, Ok(json!(thread)));
        if signs_in_on.is_some() {
            self.asks_to_sign_in(profile, signs_in_on, habitat);
        }
    }

    fn pair(&mut self, id: Option<u64>, link: &str, code: &str, name: String) {
        let Some((addresses, beside)) = client::read_invitation(link) else {
            return self.reply(
                id,
                Err("Paste the link from Add device on your computer".into()),
            );
        };
        let typed = code.trim().to_uppercase();
        let code = if typed.is_empty() {
            beside
        } else {
            typed.parse::<Code>().ok()
        };
        let Some(code) = code else {
            return self.reply(
                id,
                Err("A code is six letters and numbers, such as K7Q4M2".into()),
            );
        };
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let key = DeviceKey::generate();
            let device = DeviceId::made_at(now_ms());
            for address in &addresses {
                let introduction = Introduction {
                    id: device,
                    key: key.public(),
                    name: name.clone(),
                    kind: DeviceKind::Phone,
                };
                match client::pair(address, &code, false, introduction).await {
                    Ok((paired, _)) => {
                        let _ = done.send(Done::Paired(Ok(Box::new((paired, key))), id));
                        return;
                    }
                    Err(ClientError::Unreachable { .. }) => {}
                    Err(error) => {
                        let _ = done.send(Done::Paired(Err(words(&error)), id));
                        return;
                    }
                }
            }
            let _ = done.send(Done::Paired(Err(nobody_answers_at(&addresses)), id));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::{
        local::LocalStore,
        outbox,
        pleasantries::{Moment, say},
    };
    use meh_link::{
        api::{
            Index, LastHere, Why,
            profiles::{AgentSignIn as Listed, AgentSignInIs},
        },
        habitat::Sandboxes,
        tls::GatewayCertificate,
    };
    use meh_proto::thread::{Summary, WaitsForYou};
    use meh_telemetry::Uuid;
    use meh_testing::Pretend as _;
    use std::sync::mpsc::{Receiver, channel};

    struct Trial {
        phone: Phone,
        heard: Receiver<String>,
        home: meh_testing::Folder,
    }

    fn trial() -> Trial {
        trial_in(meh_testing::Folder::new())
    }

    fn trial_in(home: meh_testing::Folder) -> Trial {
        let (ear, heard) = channel();
        let ear = std::sync::Mutex::new(ear);
        let phone = Phone::start(
            home.clone(),
            Arc::new(move |said| drop(ear.lock().map(|ear| ear.send(said)))),
            Arc::new(|_, _| {}),
        )
        .expect("the phone starts");
        Trial { phone, heard, home }
    }

    impl Trial {
        fn hear(&self, kind: &str) -> Value {
            loop {
                let said = meh_testing::next_from(&self.heard);
                let said: Value = serde_json::from_str(&said).expect("JSON");
                if said["heard"] == kind {
                    return said;
                }
            }
        }

        fn answer_to(&self, asked: Value) -> Value {
            self.phone.ask(&asked.to_string());
            loop {
                let said = self.hear("reply");
                if said["id"] == asked["id"] {
                    return said;
                }
            }
        }
    }

    #[test]
    fn asking_for_the_fence_leaves_it_where_it_is() {
        let Trial { phone, .. } = trial();
        let first = phone.fence();
        assert_eq!(phone.fence(), first);
        let raised = phone.raise_fence();
        assert_ne!(raised, first);
        assert_eq!(phone.fence(), raised);
    }

    #[test]
    fn a_new_phone_is_unpaired() {
        let trial = trial();
        let said = trial.hear("standing");
        assert_eq!(said["standing"], "unpaired");
        assert_eq!(said["gateway"], Value::Null);
    }

    #[test]
    fn what_an_older_app_kept_of_whats_new_goes() {
        let home = meh_testing::Folder::new();
        let older = home.join("arrived.json");
        std::fs::write(&older, "{}").expect("it's written");
        let _trial = trial_in(home);
        assert!(!older.exists());
    }

    #[test]
    fn asking_before_pairing_says_why() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 1, "ask": "close"}));
        assert_eq!(said["error"], "This phone isn't paired with a gateway yet");
    }

    #[test]
    fn the_theme_can_change_before_pairing() {
        let trial = trial();
        let said =
            trial.answer_to(json!({"id": 2, "ask": "theme", "theme": "nord", "dark": false}));
        assert_eq!(said["ok"], Value::Null);
        assert_eq!(said["error"], Value::Null);
    }

    #[test]
    fn an_odd_ask_is_answered() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 3, "ask": "fly"}));
        let error = said["error"].as_str().expect("an error");
        assert!(error.starts_with("the app asked something odd"), "{error}");
    }

    #[test]
    fn pairing_says_what_to_paste() {
        let trial = trial();
        let said = trial.answer_to(
            json!({"id": 4, "ask": "pair", "link": "K7Q4M2", "name": "phone", "model": ""}),
        );
        assert_eq!(
            said["error"],
            "Paste the link from Add device on your computer"
        );
        let said = trial.answer_to(json!({
            "id": 5, "ask": "pair", "link": "https://127.0.0.1:7480/", "code": "abc", "name": "phone", "model": ""
        }));
        assert_eq!(
            said["error"],
            "A code is six letters and numbers, such as K7Q4M2"
        );
    }

    #[test]
    fn pairing_with_nothing_there_says_where_it_looked() {
        let trial = trial();
        let said = trial.answer_to(json!({
            "id": 6, "ask": "pair", "link": "https://127.0.0.1:9/#K7Q4M2", "name": "phone", "model": ""
        }));
        let error = said["error"].as_str().expect("an error");
        assert!(error.starts_with("Can't reach "), "{error}");
        assert!(!trial.home.join("paired.json").exists());
    }

    #[test]
    fn a_gateway_that_doesnt_answer_sends_you_to_your_network_and_vpn() {
        let tried = ["100.91.0.2:7433".to_owned(), "192.168.1.40:7433".to_owned()];
        let both = nobody_answers_at(&tried);
        assert!(
            both.contains("100.91.0.2:7433 or 192.168.1.40:7433"),
            "{both}"
        );
        for check in ["it's on", "same network", "Tailscale"] {
            assert!(both.contains(check), "{both}");
        }
    }

    struct Bench {
        actor: Actor,
        happened: UnboundedReceiver<Happened>,
        came: UnboundedReceiver<Came>,
        heard: Receiver<String>,
        token: String,
        home: meh_testing::Folder,
        _runtime: tokio::runtime::Runtime,
    }

    const NOBODY_LISTENS: &str = "https://127.0.0.1:9/";

    fn bench() -> Bench {
        let home = meh_testing::Folder::new();
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let (ear, heard) = channel();
        let ear = std::sync::Mutex::new(ear);
        let ear: Ear = Arc::new(move |said| drop(ear.lock().map(|ear| ear.send(said))));
        let (done, _) = unbounded_channel();
        let certificate = GatewayCertificate::generate()
            .expect("a certificate")
            .fingerprint();
        let key = DeviceKey::generate();
        let paired: Paired = serde_json::from_value(json!({
            "device": DeviceId::made_at(1), "gateway": DeviceId::made_at(1),
            "gateway_key": key.public(), "gateway_name": "gateway",
            "addresses": [NOBODY_LISTENS], "certificate": STANDARD.encode(certificate),
        }))
        .expect("paired");
        let link = Link::new(paired, key, runtime.handle().clone()).expect("a link");
        let mut stores = stores_in(&home).unwrap();
        stores.local = LocalStore::memory();
        let copies = Copies::ahead(&stores.local, EARLY);
        let (mut board, happened) = Board::new(stores);
        let news = Some(link.follow());
        board.connects(link);
        board.hears(News::All {
            index: Box::default(),
        });
        let (page, came) = conversation(ear.clone(), copies.clone());
        let actor = Actor {
            fence: Arc::new(Mutex::new(Fence::raise())),
            lock: Lock::load(lock::file(&home)),
            folded: Folded::load(folded::file(&home)),
            last: Last::load(last::file(&home)),
            here: Here::default(),
            returning: None,
            is_placed: false,
            was_seen: false,
            chose_ms: None,
            brings: None,
            told_new: None,
            large: None,
            told_lock: None,
            asked_while_locked: Vec::new(),
            answered_early: Vec::new(),
            handed: AllHanded::new(&home),
            home: home.clone(),
            mock: None,
            ear: ear.clone(),
            eye: Arc::new(|_, _| {}),
            screens: Screens::default(),
            lacks: vec![],
            runtime: runtime.handle().clone(),
            board,
            starting: Starting::default(),
            models: Models::default(),
            looking: Looking::default(),
            usage: None,
            usage_shown: BTreeSet::new(),
            load: None,
            keys: Keys::default(),
            panel: Panel::default(),
            offers: Offers::default(),
            standing: Standing::Online,
            last_heard_ms: None,
            drafts_set: 0,
            may_notify: None,
            push: None,
            told_outbox: 0,
            has_synced: true,
            news,
            page,
            waiting: None,
            can_dismiss: false,
            copies,
            done,
            outside: BTreeMap::new(),
            dirty: false,
            history: None,
            in_front: false,
            covered: false,
            left_unread: None,
            look: Look::of(Theme::System, true),
            signs_in_to: None,
            in_browser: None,
            agent_sign_in: None,
            savings: Savings::new(&home),
        };
        let mut bench = Bench {
            actor,
            happened,
            came,
            heard,
            token: String::new(),
            home,
            _runtime: runtime,
        };
        bench.actor.tell_lock();
        bench.heard();
        bench
    }

    impl Bench {
        fn thread(&mut self, question: Option<QuestionId>) -> ThreadId {
            let thread = ThreadId::made_at(now_ms());
            let project = ProjectId::made_at(1);
            let summary = json!({
                "seq": 1, "title": "Fix the login", "profile": meh_proto::id::ProfileId::made_at(1),
                "choice": {"model": "opus", "effort": null}, "parent": null, "running": false,
                "question": question, "waiting_since_ms": null, "paused_until_ms": null,
                "auto_resume": false, "failed": false, "pr": null,
                "usage": meh_proto::event::Usage::default(), "last_active_ms": 0,
            });
            let listed = meh_link::api::Listed::new(
                DeviceId::made_at(1),
                project,
                serde_json::from_value(summary).expect("a summary"),
            );
            self.actor
                .board
                .index
                .beneath(|index| index.threads.insert(thread, listed));
            thread
        }

        fn show(&mut self, thread: ThreadId) {
            self.show_with(thread, &json!([]));
        }

        fn show_with(&mut self, thread: ThreadId, content: &Value) -> MessageId {
            let id = MessageId::made_at(3);
            let summary = self.actor.board.index.threads[&thread].summary.clone();
            let event = serde_json::from_value(json!({
                "seq": 1, "at_ms": 1, "kind": "user_message", "id": id,
                "content": content, "device": self.actor.own(),
            }));
            let mut copy = meh_client::copies::Copy::starting(summary);
            copy.events.push(event.expect("an event"));
            self.actor.copies.keep(thread, copy);
            self.actor.page.open(&self.actor.board, thread, None);
            self.is_ready();
            self.heard();
            id
        }

        fn is_ready(&mut self) {
            self.actor
                .page
                .set_up(&self.actor.board, around(Look::of(Theme::System, true)));
            self.heard();
            let ready = json!({"ask": "page_said", "said": {"call": "ready"}});
            self.ask(ready);
            let start = self.last_told("start");
            self.token = start["token"].as_str().expect("a token").into();
        }

        fn ask(&mut self, ask: Value) {
            let mut ask = ask;
            ask["id"] = json!(1);
            if ask["ask"] == "draft" && ask["set"].is_null() {
                ask["set"] = json!(self.actor.drafts_set);
            }
            self.actor.ask(serde_json::from_value(ask).expect("an ask"));
            self.actor.settle();
        }

        fn heard(&self) -> Vec<Value> {
            let heard = self.heard.try_iter();
            heard
                .map(|said| serde_json::from_str(&said).expect("JSON"))
                .collect()
        }

        fn typed(&self, key: &str) -> Option<&str> {
            let text = self.actor.board.drafts().text(&Of::keyed(key)?);
            (!text.is_empty()).then_some(text)
        }

        fn on_disk(&self, key: &str) -> Option<String> {
            self.actor.board.drafts().flush();
            let older = || Ok(Vec::new());
            let folder = drafts::folder(&self.home);
            let drafts = drafts::Drafts::open(&folder, older, [], now_ms()).unwrap();
            let text = drafts.text(&Of::keyed(key)?);
            (!text.is_empty()).then(|| text.to_owned())
        }

        fn attach(&mut self, key: &str, name: &str, bytes: &[u8]) -> Value {
            let (of, bytes) = (Of::keyed(key).expect("a key"), bytes.to_vec());
            let keeper = self.actor.board.drafts().keeper();
            let kept = keeper.keep(name, Brings::Bytes(bytes), now_ms());
            self.actor.finished(Done::Attached(None, of, kept));
            let told = self.heard().pop().expect("it's told");
            assert_eq!(
                (&told["heard"], &told["key"]),
                (&json!("attached"), &json!(key))
            );
            told["attached"].clone()
        }

        fn say(&mut self, thread: ThreadId, text: &str) {
            let draft = json!({"ask": "draft", "key": thread, "text": text});
            self.ask(draft);
            self.ask(json!({"ask": "say", "thread": thread, "text": text}));
        }

        fn last_told(&self, what: &str) -> Value {
            let heard = self.heard().into_iter();
            let mut told = heard.filter_map(|said| {
                let told = said["js"].as_str()?.strip_prefix("meh.hear(")?;
                serde_json::from_str::<Value>(told.strip_suffix(')')?).ok()
            });
            told.rfind(|told| told["tell"] == what).expect("it's told")
        }

        fn gateway(&self) -> DeviceId {
            let link = self.actor.board.link.as_ref();
            link.expect("a link").paired().gateway
        }

        fn can_start(&mut self) -> ProjectId {
            let (own, project) = (self.gateway(), ProjectId::made_at(1));
            let profile = meh_proto::id::ProfileId::made_at(1);
            let info = json!({"online": true, "projects": [project], "profiles": [profile]});
            let shared = json!({
                "name": "Claude", "harness": "claude_code",
                "account": {"type": "subscription", "email": null, "plan": null},
            });
            let device =
                json!({"name": "atlas", "kind": "computer", "key": DeviceKey::generate().public()});
            self.actor.board.index.beneath(|index| {
                let worker = serde_json::from_value(info).expect("a worker");
                index.workers.insert(own, worker);
                let state = &mut index.state;
                let named = serde_json::from_value(json!({
                    "name": "api", "remote": null, "setup": {}, "limits": {},
                }));
                state.projects.insert(project, named.expect("a project"));
                let shared = serde_json::from_value(shared).expect("a profile");
                state.profiles.insert(profile, shared);
                let device = serde_json::from_value(device).expect("a device");
                state.devices.insert(own, device);
            });
            project
        }

        fn trouble(&self) -> String {
            let heard = self.heard();
            let trouble = heard.iter().find(|said| said["heard"] == "trouble");
            trouble.expect("trouble")["text"]
                .as_str()
                .expect("words")
                .into()
        }
    }

    fn locked() -> (Bench, ThreadId, QuestionId) {
        let mut bench = bench();
        let question = QuestionId::made_at(5);
        let thread = bench.thread(Some(question));
        bench.show(thread);
        bench.ask(json!({"ask": "choose_lock", "on": true}));
        bench.ask(json!({"ask": "lock"}));
        bench.heard();
        (bench, thread, question)
    }

    #[test]
    fn a_locked_phone_sends_answers_and_shows_nothing_until_its_you() {
        let (mut bench, thread, question) = locked();
        let answer = json!({
            "ask": "answer", "thread": thread, "question": question, "text": "Yes",
        });
        for ask in [
            answer.clone(),
            json!({"ask": "say", "thread": thread, "text": "Delete it"}),
            json!({"ask": "tell", "thread": thread, "command": {"do": "archive"}}),
            json!({"ask": "choose_lock", "on": false}),
            json!({"ask": "forget"}),
        ] {
            bench.ask(ask.clone());
            let heard = bench.heard();
            let reply = heard.iter().find(|said| said["heard"] == "reply");
            assert_eq!(reply.expect("a reply")["error"], "meh is locked", "{ask}");
        }
        assert_eq!(bench.actor.board.waiting(), 0);
        assert!(!bench.actor.board.answers().is_going(question));

        bench.ask(json!({"ask": "unlock"}));
        bench.ask(answer);
        assert!(bench.actor.board.answers().is_going(question));
    }

    #[test]
    fn what_someone_taps_in_a_locked_conversation_isnt_done_once_its_you() {
        let (mut bench, thread, question) = locked();
        let answer = json!({"call": "answer", "question": question, "text": "Yes"});
        says(&mut bench, thread, answer.clone());
        bench.ask(json!({"ask": "unlock"}));
        assert!(!bench.actor.board.answers().is_going(question));
        says(&mut bench, thread, answer);
        assert!(bench.actor.board.answers().is_going(question));
    }

    #[test]
    fn what_waits_for_you_is_answered_if_the_phone_leaves_its_gateway_first() {
        let (mut bench, thread, _) = locked();
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.ask(json!({"ask": "served", "path": "/nothing"}));
        assert!(bench.heard().is_empty());
        bench.actor.finished(Done::Forgot(None));
        let heard = bench.heard().into_iter();
        let replies: Vec<_> = heard.filter(|said| said["heard"] == "reply").collect();
        let left = json!("This phone left its gateway");
        assert_eq!(replies.len(), 2);
        assert!(replies.iter().all(|said| said["error"] == left));
        assert!(bench.actor.asked_while_locked.is_empty());
    }

    #[test]
    fn nothing_of_a_gateway_is_left_once_the_phone_leaves_it() {
        let paired = |bench: &Bench| {
            let link = bench.actor.board.link.as_ref().expect("a link");
            Done::Paired(
                Ok(Box::new((link.paired().clone(), DeviceKey::generate()))),
                None,
            )
        };
        let leaves: [fn(&mut Bench, Done); 4] = [
            |bench, paired| bench.actor.finished(paired),
            |bench, _| bench.actor.finished(Done::Forgot(None)),
            |bench, _| bench.actor.enter_mock(None, None, true),
            |bench, _| bench.actor.exit_mock(None),
        ];
        for (at, leave) in leaves.into_iter().enumerate() {
            let mut bench = bench();
            let _inside = bench._runtime.handle().clone();
            let thread = bench.thread(None);
            bench.show(thread);
            let actor = &mut bench.actor;
            actor.history = Some(History::default());
            actor.outside.insert(QuestionId::made_at(1), 1);
            let paired = paired(&bench);
            leave(&mut bench, paired);
            let actor = &bench.actor;
            assert_eq!(actor.page.thread(), None, "{at}");
            assert!(actor.history.is_none(), "{at}");
            assert!(actor.outside.is_empty(), "{at}");
            assert!(!actor.has_synced, "{at}");
        }
    }

    #[test]
    fn a_page_that_loads_while_its_locked_is_ready_once_its_you() {
        let (mut bench, ..) = locked();
        bench.ask(json!({"ask": "page_said", "said": {"call": "ready"}}));
        assert!(!bench.heard().iter().any(|said| said["heard"] == "page"));
        bench.ask(json!({"ask": "unlock"}));
        bench.last_told("start");
    }

    #[test]
    fn a_thread_opened_while_its_locked_shows_once_its_you() {
        let (mut bench, shown, _) = locked();
        let wanted = bench.thread(None);
        bench.ask(json!({"ask": "open", "thread": wanted}));
        assert_eq!(bench.actor.page.thread(), Some(shown));
        bench.ask(json!({"ask": "unlock"}));
        assert_eq!(bench.actor.page.thread(), Some(wanted));
    }

    #[test]
    fn a_link_and_a_search_from_while_its_locked_go_on_once_its_you() {
        let (mut bench, ..) = locked();
        let old = ThreadId::made_at(9);
        bench.ask(json!({"ask": "open_link", "url": meh_client::link_to(old)}));
        bench.ask(json!({"ask": "jump", "typed": "login"}));
        let went_on = |bench: &Bench| {
            let heard = bench.heard().into_iter();
            let heard = heard.map(|said| said["heard"].clone());
            let mut of_them = heard.filter(|what| what == "go" || what == "found");
            [of_them.next(), of_them.next()]
        };
        assert_eq!(went_on(&bench), [None, None]);
        bench.ask(json!({"ask": "unlock"}));
        assert_eq!(went_on(&bench), [Some(json!("go")), Some(json!("found"))]);
    }

    #[test]
    fn a_sign_in_you_left_meh_for_and_what_loads_meanwhile_wait_until_its_you() {
        let (mut bench, thread, _) = locked();
        let on = bench.gateway();
        let asks = [
            json!({"ask": "start_agent_sign_in", "device": on, "harness": "nothing"}),
            json!({"ask": "end_agent_sign_in"}),
            json!({"ask": "finish_chat_gpt_sign_in", "device": on, "back": "?code=1"}),
            json!({"ask": "picture", "thread": thread, "path": "a.png"}),
            json!({"ask": "frame", "path": "/nothing"}),
            json!({"ask": "served", "path": "/nothing"}),
        ];
        for ask in &asks {
            bench.ask(ask.clone());
        }
        assert_eq!(bench.heard(), [json!(null); 0], "nothing is refused");
        assert_eq!(bench.actor.asked_while_locked.len(), asks.len());
        bench.ask(json!({"ask": "unlock"}));
        assert!(bench.actor.asked_while_locked.is_empty());
        let replies = |said: &Value| said["heard"] == "reply" && said["error"] != "meh is locked";
        assert!(bench.heard().iter().filter(|said| replies(said)).count() > 1);
    }

    #[test]
    fn a_locked_phone_in_front_reads_nothing_for_you() {
        let (mut bench, ..) = locked();
        bench.ask(json!({"ask": "in_front"}));
        assert!(!bench.actor.is_looked_at());
        bench.ask(json!({"ask": "unlock"}));
        assert!(bench.actor.is_looked_at());
    }

    #[test]
    fn a_lock_is_offered_once_its_paired_and_only_until_you_choose() {
        let last = |bench: &Bench| {
            let heard = bench.heard();
            heard.into_iter().rfind(|said| said["heard"] == "lock")
        };
        let mut bench = bench();
        let told = bench.actor.told_lock.as_ref();
        assert_eq!(told.expect("it's told")["is_unasked"], true);
        bench.ask(json!({"ask": "choose_lock", "on": false}));
        let chosen =
            json!({"heard": "lock", "is_on": false, "is_locked": false, "is_unasked": false});
        assert_eq!(last(&bench), Some(chosen));
        bench.ask(json!({"ask": "covered", "on": false}));
        assert_eq!(last(&bench), None, "it's only told when it changes");
    }

    #[test]
    fn a_message_you_edit_waits_also_when_the_app_was_closed_meanwhile() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        bench.say(thread, "One");
        let message = bench.last_told("sending")["messages"][0]["id"].clone();
        let about = |call: &str| json!({"call": call, "message": message});
        let is_held = |bench: &Bench| bench.last_told("sending")["messages"][0]["held"].clone();
        says(&mut bench, thread, about("beginEdit"));
        assert_eq!(is_held(&bench), true);
        says(&mut bench, thread, about("leaveEdit"));
        assert_eq!(is_held(&bench), false);

        says(&mut bench, thread, about("beginEdit"));
        let left = Outbox::open(outbox::folder(&bench.home));
        let id = serde_json::from_value(message.clone()).expect("an ID");
        assert!(left.is_held(id), "it's on disk");

        let mut edit = about("editMessage");
        edit["text"] = "Two".into();
        says(&mut bench, thread, edit);
        let heard = bench.last_told("sending")["messages"][0].clone();
        assert_eq!(heard["held"], false);
        assert_eq!(heard["content"][0]["text"], "Two");
    }

    #[test]
    fn the_page_hears_that_what_it_asked_for_didnt_get_through() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let id = bench.show_with(thread, &json!([{"type": "text", "text": "One"}]));
        says(
            &mut bench,
            thread,
            json!({"call": "sendNow", "message": id}),
        );
        bench.happens();
        bench.page_comes();
        let settled = bench.last_told("settled");
        assert_eq!(settled["ended"], "refused");
        assert_eq!(settled["message"], json!(id));
    }

    #[test]
    fn what_you_send_is_on_the_page_at_once_and_waits_without_an_answer() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        bench.say(thread, "One");
        assert_eq!(bench.typed(&thread.to_string()), None);
        let message = &bench.last_told("sending")["messages"][0];
        let is_on_its_way = json!({"text": "One", "not_sent": null});
        let text = &message["content"][0]["text"];
        assert_eq!(
            json!({"text": text, "not_sent": message["not_sent"]}),
            is_on_its_way
        );
        bench.happens();
        assert!(!bench.heard().iter().any(|said| said["heard"] == "trouble"));
        let outbox = Outbox::open(outbox::folder(&bench.home));
        assert_eq!(outbox.waiting(bench.gateway()), 1, "it's on disk");
        assert_eq!(bench.actor.board.waiting(), 1);
    }

    #[test]
    fn a_new_thread_is_there_at_once_and_its_words_come_back() {
        let mut bench = bench();
        let project = bench.can_start();
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
        bench.ask(json!({"ask": "start", "project": project, "text": "Fix it"}));
        let heard = bench.heard();
        let reply = heard.iter().find(|said| said["heard"] == "reply");
        assert_eq!(bench.typed("new"), None);
        let thread = heard.last().expect("a reply")["ok"].clone();
        assert!(reply.is_some() && thread.is_string(), "{heard:?}");
        let view = heard.iter().rfind(|said| said["heard"] == "view");
        let title = &view.expect("a view")["threads"][thread.as_str().expect("an ID")]["title"];
        assert_eq!(title, "Fix it");

        let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
        bench.is_ready();
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.flush();
        let load = bench.last_told("load");
        assert_eq!(load["sending"][0]["starts"], true, "{load}");
        let message = bench.actor.board.unsent(thread)[0].id;
        bench.isnt_going(message);
        says(
            &mut bench,
            thread,
            json!({"call": "takeBack", "message": message}),
        );
        assert_eq!(bench.typed("new"), Some("Fix it"));
        let over = json!({"heard": "start_over", "project": project});
        assert!(bench.heard().contains(&over));
        assert!(!bench.actor.board.index.threads.contains_key(&thread));
    }

    #[test]
    fn a_model_that_isnt_there_is_refused_and_nothing_you_typed_or_chose_is_lost() {
        let mut bench = bench();
        let project = bench.can_start();
        let (own, lab) = (bench.gateway(), DeviceId::made_at(8));
        let profiles = &bench.actor.board.index.state.profiles;
        let of = *profiles.keys().next().expect("a profile");
        let signed_in = |bench: &mut Bench, is_there: bool| {
            bench.actor.board.index.beneath(|index| {
                let its = &mut index.workers.get_mut(&lab).expect("lab").agents;
                its.profiles = is_there.then_some(of).into_iter().collect();
            });
        };
        let models = json!({"said_by": [own, lab], "all": [
            {"id": "opus", "name": "Opus", "description": "", "efforts": [],
             "default_effort": null, "is_default": true},
            {"id": "early", "name": "Early", "description": "", "efforts": [],
             "default_effort": null, "is_default": false, "only_on": [lab]},
        ]});
        bench.actor.board.index.beneath(|index| {
            let (worker, device) = (
                index.workers[&own].clone(),
                index.state.devices[&own].clone(),
            );
            index.workers.insert(lab, worker);
            index.state.devices.insert(lab, device);
            let shared = index.state.projects.get_mut(&project).expect("api");
            shared.remote = Some("git@x:y.git".into());
            let models = serde_json::from_value(models).expect("models");
            index.models.insert(of, models);
        });
        signed_in(&mut bench, false);
        bench.ask(json!({"ask": "compose", "project": project}));
        bench.ask(json!({"ask": "pick", "pick": {"kind": "device"}}));
        let early = json!({"model": "early"});
        let pick = json!({"kind": "model", "profile": of, "choice": early});
        bench.ask(json!({"ask": "pick", "pick": pick}));
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
        bench.heard();
        let start = json!({"ask": "start", "project": project, "text": "Fix it"});
        bench.ask(start.clone());
        assert_eq!(bench.heard()[0]["error"], "Early isn't on atlas yet.");
        assert_eq!(bench.typed("new"), Some("Fix it"));

        signed_in(&mut bench, true);
        bench.ask(start);
        let heard = bench.heard();
        let thread = heard.last().expect("a reply")["ok"].clone();
        let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
        let choice = &bench.actor.board.index.threads[&thread].summary.choice;
        assert_eq!(json!(choice), early);
        bench.is_ready();
        bench.ask(json!({"ask": "open", "thread": thread}));
        let message = bench.actor.board.unsent(thread)[0].id;
        bench.isnt_going(message);
        let back = json!({"call": "takeBack", "message": message});
        says(&mut bench, thread, back);
        assert_eq!(bench.typed("new"), Some("Fix it"));
        bench.ask(json!({"ask": "compose", "project": project}));
        bench.heard();
        bench.flush();
        let heard = bench.heard();
        let start = heard.iter().find(|said| said["heard"] == "start");
        let title = &start.expect("choices")["title"];
        assert_eq!(title["said"], "api, Anywhere, Claude, Early");
    }

    #[test]
    fn times_are_in_the_zone_the_phone_is_in() {
        let mut bench = bench();
        let afternoon_in_california = 1_797_635_760_000;
        let clock = || words::clock(afternoon_in_california);
        bench.ask(json!({"ask": "zone", "name": "America/Los_Angeles", "is_24_hour": true}));
        assert_eq!(clock(), "15:16");
        bench.ask(json!({"ask": "zone", "name": "America/Los_Angeles", "is_24_hour": false}));
        assert_eq!(clock(), "3:16 PM");
        let greeting = say(Moment::NewThread, afternoon_in_california);
        assert!(Moment::NewThread.lines(15).contains(&greeting));
        bench.ask(json!({"ask": "zone", "name": "Asia/Kathmandu"}));
        assert_eq!(clock(), "5:01 AM");
        bench.ask(json!({"ask": "zone", "name": "Asia/Kathmandu", "is_24_hour": true}));
        assert_eq!(clock(), "05:01");
        bench.ask(json!({"ask": "zone", "name": "Nowhere/Land"}));
        assert_eq!(clock(), "05:01", "a zone it doesn't know changes nothing");
    }

    fn went_elsewhere(bench: &mut Bench, thread: ThreadId, at_ms: u64) {
        let last_here = Some(LastHere {
            thread,
            device: DeviceId::made_at(77),
            at_ms,
        });
        bench.actor.told(Told::News(News::LastHere { last_here }));
    }

    fn was_away(bench: &mut Bench, minutes: u64) {
        bench.ask(json!({"ask": "in_back"}));
        let kept = json!({
            "thread": bench.actor.page.thread(), "is_covered": bench.actor.covered,
            "left_ms": now_ms() - minutes * 60_000, "used_ms": 1,
        });
        let file = last::file(&bench.home);
        std::fs::write(&file, kept.to_string()).unwrap();
        bench.actor.last = Last::load(file);
        bench.heard();
    }

    fn reconnects(bench: &mut Bench) {
        let index = Box::new(Index::clone(&bench.actor.board.index));
        bench.actor.told(Told::News(News::All { index }));
    }

    fn went_on(bench: &mut Bench) -> Option<(Value, Value)> {
        bench.flush();
        let heard = bench.heard().into_iter();
        let mut went = heard.filter(|said| said["heard"] == "went_on");
        went.next()
            .map(|said| (said["thread"].clone(), said["from"].clone()))
    }

    fn follows(bench: &mut Bench) -> Option<(Value, Value)> {
        reconnects(bench);
        went_on(bench)
    }

    fn with_two_threads() -> (Bench, ThreadId, ThreadId) {
        let mut bench = bench();
        let (own, other) = (bench.thread(None), ThreadId::made_at(5));
        let listed = bench.actor.board.index.threads[&own].clone();
        let index = &mut bench.actor.board.index;
        index.beneath(|index| index.threads.insert(other, listed));
        bench.ask(json!({"ask": "open", "thread": own}));
        bench.ask(json!({"ask": "in_front"}));
        went_elsewhere(&mut bench, other, 2);
        (bench, own, other)
    }

    #[test]
    fn a_phone_opens_what_you_used_elsewhere_once_you_were_away_for_a_while() {
        let (mut bench, own, other) = with_two_threads();
        let went = Some((json!(other), json!(own)));
        assert_eq!(follows(&mut bench), None, "you're using it");
        was_away(&mut bench, 29);
        bench.ask(json!({"ask": "in_front"}));
        assert_eq!(follows(&mut bench), None, "you were just here");

        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "in_front"}));
        assert_eq!(went_on(&mut bench), None, "its list is an old one");
        assert_eq!(follows(&mut bench), went);
        assert_eq!(follows(&mut bench), None, "once");
        bench.ask(json!({"ask": "open", "thread": other}));
        let later = Instant::now() + Duration::from_secs(60);
        assert_eq!(bench.actor.here.says_in(later), None, "it opened it itself");
        bench.ask(json!({"ask": "chose", "thread": other}));
        assert!(bench.actor.here.says_in(later).is_some(), "you did too");
        bench.ask(json!({"ask": "open", "thread": own}));

        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "draft", "key": own, "text": "Half a rep"}));
        bench.ask(json!({"ask": "in_front"}));
        assert_eq!(follows(&mut bench), None, "you were writing");
    }

    #[test]
    fn a_phone_stays_where_you_chose_to_go() {
        let (mut bench, own, other) = with_two_threads();
        let same = json!({"ask": "chose", "thread": own});
        let link = json!({"ask": "open_link", "url": format!("meh://thread/{own}")});
        for (chosen, at) in [
            (same.clone(), "a notification of the open thread"),
            (link, "a link to it"),
            (json!({"ask": "close"}), "the settings"),
            (json!({"ask": "open", "thread": other}), "another thread"),
        ] {
            bench.ask(json!({"ask": "open", "thread": own}));
            was_away(&mut bench, 31);
            bench.ask(json!({"ask": "in_front"}));
            bench.ask(chosen);
            assert_eq!(follows(&mut bench), None, "{at}");
        }

        bench.ask(json!({"ask": "open", "thread": own}));
        was_away(&mut bench, 31);
        bench.ask(same);
        bench.ask(json!({"ask": "in_front"}));
        assert_eq!(
            follows(&mut bench),
            None,
            "you tapped before it was in front"
        );

        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "in_front"}));
        assert!(follows(&mut bench).is_some(), "that was the last time");

        was_away(&mut bench, 31);
        bench.actor.chooses(Some(own));
        bench.actor.chose_ms = Some(now_ms() - 31 * 60_000);
        bench.ask(json!({"ask": "in_front"}));
        assert!(follows(&mut bench).is_some(), "you never unlocked it then");
    }

    #[test]
    fn a_screen_thats_made_again_isnt_your_choice() {
        let (mut bench, _, other) = with_two_threads();
        bench.ask(json!({"ask": "close"}));
        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "in_front"}));
        bench.ask(json!({"ask": "close"}));
        assert_eq!(follows(&mut bench), Some((json!(other), Value::Null)));

        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "in_front"}));
        bench.ask(json!({"ask": "chose"}));
        bench.ask(json!({"ask": "close"}));
        assert_eq!(follows(&mut bench), None, "you went to the settings");
    }

    #[test]
    fn a_locked_phone_follows_you_once_its_unlocked() {
        let (mut bench, own, other) = with_two_threads();
        bench.ask(json!({"ask": "choose_lock", "on": true}));
        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "lock"}));
        bench.ask(json!({"ask": "in_front"}));
        assert_eq!(follows(&mut bench), None);
        bench.ask(json!({"ask": "in_back"}));
        bench.ask(json!({"ask": "unlock"}));
        bench.ask(json!({"ask": "in_front"}));
        let went = Some((json!(other), json!(own)));
        assert_eq!(
            went_on(&mut bench),
            went,
            "asking for your face isn't leaving"
        );
    }

    #[test]
    fn leaving_the_demo_brings_back_when_you_left() {
        let (mut bench, own, _) = with_two_threads();
        bench.ask(json!({"ask": "in_back"}));
        let left = bench.actor.last.left();
        assert!(left.is_some());
        bench.actor.enter_mock(None, None, true);
        assert_eq!(bench.actor.last.left(), None);
        bench.actor.exit_mock(None);
        assert_eq!(bench.actor.last.left(), left);
        assert_eq!(bench.actor.last.thread(), Some(own));
    }

    #[test]
    fn a_phone_that_was_closed_opens_the_thread_it_had() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.ask(json!({"ask": "in_front"}));
        bench.ask(json!({"ask": "in_back"}));
        bench.actor.last = Last::load(last::file(&bench.home));
        let last = |bench: &mut Bench| {
            bench.flush();
            let mut heard = bench.heard().into_iter();
            heard.find(|said| said["heard"] == "view").expect("a view")["last"].clone()
        };
        let is = json!({"thread": thread, "covered": false});
        assert_eq!(last(&mut bench), is);
        bench
            .actor
            .board
            .index
            .beneath(|index| index.threads.clear());
        let is_gone = json!({"thread": null, "covered": false});
        assert_eq!(last(&mut bench), is_gone, "a new thread, then");
        bench.actor.last.forget();
        assert_eq!(last(&mut bench), Value::Null, "you were never here");
    }

    #[test]
    fn a_phone_opens_a_new_thread_once_the_one_it_had_was_archived() {
        let (mut bench, own, _) = with_two_threads();
        bench
            .actor
            .told(Told::News(News::LastHere { last_here: None }));
        was_away(&mut bench, 31);
        let project = bench.actor.board.index.threads[&own].project;
        let index = &mut bench.actor.board.index;
        index.beneath(|index| {
            let shared = meh_link::shared::Project::default();
            index.state.projects.insert(project, shared);
            let summary = &mut index.threads.get_mut(&own).unwrap().summary;
            summary.archived = Some(meh_proto::event::Archived::Merged);
        });
        bench.ask(json!({"ask": "in_front"}));
        reconnects(&mut bench);
        bench.flush();
        let went = json!({"heard": "went_on", "thread": null, "project": project, "from": own});
        assert!(bench.heard().contains(&went));
        bench.ask(json!({"ask": "close"}));
        bench.ask(json!({"ask": "in_back"}));
        assert_eq!(bench.actor.last.thread(), None, "it doesn't open it again");
    }

    #[test]
    fn the_gateway_knows_when_the_phone_sleeps() {
        let mut bench = bench();
        bench.ask(json!({"ask": "in_front"}));
        assert!(bench.actor.news.is_some());
        bench.ask(json!({"ask": "falls_asleep"}));
        assert!(bench.actor.news.is_some(), "it came back in time");
        bench.ask(json!({"ask": "in_back"}));
        assert!(bench.actor.news.is_some(), "it still rings for a while");
        bench.ask(json!({"ask": "falls_asleep"}));
        assert!(bench.actor.news.is_none());
        bench.ask(json!({"ask": "in_front"}));
        assert!(bench.actor.news.is_some());
    }

    #[test]
    fn a_picture_goes_along_with_or_without_words() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        let photo = bench.attach(&thread.to_string(), "photo.jpg", &[0xff, 0xd8, 0xff]);
        let photo = &photo[0]["id"];
        bench.ask(json!({"ask": "say", "thread": thread, "text": " ", "files": [photo]}));
        let sending = bench.last_told("sending");
        let content = &sending["messages"][0]["content"];
        assert_eq!(content[0]["mime"], "image/jpeg", "{sending}");
        let message = bench.actor.board.unsent(thread)[0].id;
        let sent = bench.actor.board.outbox().get(message).expect("it's sent");
        assert_eq!(sent.content.len(), 1, "no empty words beside it");
    }

    #[test]
    fn a_file_comes_back_with_the_words_of_a_thread_that_never_started() {
        let mut bench = bench();
        let project = bench.can_start();
        let file = bench.attach("new", "notes.md", b"hi")[0]["id"].clone();
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Read this"}));
        bench
            .ask(json!({"ask": "start", "project": project, "text": "Read this", "files": [file]}));
        assert_eq!(bench.typed("new"), None);
        assert!(bench.actor.board.drafts().attached(&Of::New).is_empty());
        let heard = bench.heard();
        let thread = heard.last().expect("a reply")["ok"].clone();
        let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
        bench.is_ready();
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.actor.flush();
        let message = bench.actor.board.unsent(thread)[0].id;
        bench.isnt_going(message);
        says(
            &mut bench,
            thread,
            json!({"call": "takeBack", "message": message}),
        );
        let heard = bench.heard();
        let back = heard.iter().find(|said| said["heard"] == "attached");
        let back = &back.expect("it's back")["attached"][0];
        assert_eq!(back["name"], "notes.md");
        let path = back["path"].as_str().expect("a path");
        assert_eq!(std::fs::read(path).expect("it's there"), b"hi");
        assert_eq!(bench.typed("new"), Some("Read this"));
    }

    #[test]
    fn words_stay_on_disk_when_the_message_couldnt_be_kept() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        let folder = outbox::folder(&bench.home);
        std::fs::write(&folder, "a file, so nothing can be kept in it").expect("a file");
        bench.say(thread, "One");
        assert_eq!(bench.typed(&thread.to_string()), None);
        let kept = bench.on_disk(&thread.to_string());
        assert_eq!(kept.as_deref(), Some("One"));
        bench.happens();
        bench.happens();
        let trouble = bench.trouble();
        assert!(
            trouble.starts_with("Couldn't keep your message"),
            "{trouble}"
        );
    }

    #[test]
    fn skills_come_from_the_gateway_for_a_new_thread_and_for_an_open_one() {
        let mut bench = bench();
        let project = bench.can_start();
        let thread = bench.thread(None);
        let starting = &bench.actor.starting;
        let new = starting.in_project(&bench.actor.board.index, project);
        assert!(
            new.whose_skills(project).is_some(),
            "a place and an account"
        );
        let says = Arc::<meh_client::link::says::Says>::default();
        let within = bench._runtime.enter();
        bench.actor.board.connects(says.link());
        drop(within);
        let index = Box::new(bench.actor.board.index.clone());
        bench.actor.board.hears(News::All { index });
        for (of, asked) in [
            (json!({"project": project}), "GetProjectSkills"),
            (json!({"thread": thread}), "GetThreadSkills"),
        ] {
            says.holds(asked);
            let mut ask = of.clone();
            ask["ask"] = json!("skills");
            (ask["text"], ask["cursor"]) = (json!("$sh"), json!(3));
            bench.ask(ask.clone());
            let menu = &bench.heard()[0]["ok"];
            assert_eq!(menu["choices"], json!([]), "nobody has said yet");
            let there = json!({"skills": [{"name": "acme-skills:ship"}], "is_all": true});
            says.will_say_to(asked, Ok(there));
            while !bench.heard().contains(&json!({"heard": "skills"})) {
                bench.happens();
            }
            bench.ask(ask.clone());
            assert_eq!(
                bench.heard()[0]["ok"]["choices"][0]["written"],
                "$acme-skills:ship "
            );
            (ask["text"], ask["cursor"]) = (json!("ship"), json!(4));
            bench.ask(ask);
            assert_eq!(bench.heard()[0]["ok"], Value::Null);
        }
    }

    #[test]
    fn a_new_thread_starts_and_asks_for_the_sign_in_it_waits_for() {
        let mut bench = bench();
        let project = bench.can_start();
        let own = bench.gateway();
        bench.ask(json!({"ask": "compose", "project": project}));
        let signed_out = |bench: &mut Bench, account: Option<Value>| {
            bench.actor.board.index.beneath(|index| {
                let its = &mut index.workers.get_mut(&own).expect("atlas").agents;
                its.profiles.clear();
                its.own_sign_ins = Some(BTreeMap::new());
                let profile = index.state.profiles.values_mut().next();
                if let Some(account) = account {
                    profile.expect("a profile").account =
                        serde_json::from_value(account).expect("an account");
                }
            });
        };
        let start = json!({"ask": "start", "project": project, "text": "Fix it"});
        signed_out(&mut bench, None);
        bench.heard();
        bench.ask(start.clone());
        let heard = bench.heard();
        let sheet = heard.iter().find(|said| said["heard"] == "sign_in");
        assert_eq!(sheet.expect("the sheet")["device"], json!(own));
        let reply = heard.iter().find(|said| said["heard"] == "reply");
        assert!(reply.expect("a reply")["ok"].is_string(), "{heard:?}");
        assert_eq!(bench.actor.board.index.threads.len(), 1);

        assert_eq!(sheet.expect("the sheet")["habitat"], "worktree");

        let (first, lab) = (DeviceId::made_at(0), DeviceId::made_at(8));
        bench.actor.board.index.beneath(|index| {
            index.state.habitat = HabitatKind::Sandbox;
            index.state.projects.get_mut(&project).expect("api").remote =
                Some("git@github.com:acme/api.git".into());
            let (info, device) = (
                index.workers[&own].clone(),
                index.state.devices[&own].clone(),
            );
            for id in [first, lab] {
                index.workers.insert(id, info.clone());
                index.state.devices.insert(id, device.clone());
            }
            index.workers.get_mut(&own).expect("atlas").online = false;
            index.workers.get_mut(&first).expect("first").online = false;
            for info in index.workers.values_mut() {
                info.habitats.sandboxes = Some(Sandboxes::Ready);
            }
        });
        bench.ask(json!({"ask": "compose", "project": project}));
        bench.ask(json!({"ask": "pick", "pick": {"kind": "device"}}));
        bench.heard();
        bench.ask(start.clone());
        let heard = bench.heard();
        let sheet = heard.iter().find(|said| said["heard"] == "sign_in");
        let sheet = sheet.expect("the sheet");
        assert_eq!(sheet["device"], json!(lab), "where it goes");
        assert_eq!(sheet["habitat"], "sandbox", "and how it runs there");
        bench.actor.board.index.beneath(|index| {
            index.state.habitat = HabitatKind::Worktree;
            index.workers.retain(|id, _| *id == own);
            index.workers.get_mut(&own).expect("atlas").online = true;
        });

        bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
        let on_device = json!({"type": "on_device", "way": "bedrock"});
        signed_out(&mut bench, Some(on_device));
        bench.heard();
        bench.ask(start);
        let heard = bench.heard();
        let reply = heard.last().expect("a reply");
        assert_eq!(reply["error"], "Claude isn't signed in on atlas.");
        assert!(!heard.iter().any(|said| said["heard"] == "sign_in"));
        assert_eq!(bench.typed("new"), Some("Fix it"));
        assert_eq!(bench.actor.board.index.threads.len(), 2);
    }

    #[test]
    fn a_new_thread_whose_project_is_gone_says_it_isnt_there() {
        let mut bench = bench();
        let project = bench.can_start();
        bench.ask(json!({"ask": "start", "project": project, "text": "Fix it"}));
        let heard = bench.heard();
        let thread = heard.last().expect("a reply")["ok"].clone();
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.flush();
        bench.heard();
        let index = &mut bench.actor.board.index;
        index.beneath(|index| {
            index.state.projects.remove(&project);
            index.threads.clear();
        });
        bench.flush();
        let gone = json!({"heard": "waiting", "thread": thread, "waiting": "gone"});
        assert_eq!(
            bench.heard().iter().filter(|said| **said == gone).count(),
            1
        );
        bench.flush();
        assert!(!bench.heard().contains(&gone), "it's said once");
    }

    #[test]
    fn the_sidebar_isnt_built_again_just_because_something_waits() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        bench.say(thread, "One");
        bench.happens();
        assert!(bench.actor.dirty, "it was tried");
        bench.flush();
        bench.happens();
        assert!(!bench.actor.dirty);
    }

    #[test]
    fn what_an_older_app_left_waiting_is_taken_over_once() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let gateway = bench.gateway();
        let outgoing = json!({"thread": thread, "message": MessageId::made_at(5), "text": "One"});
        let old = json!({"typed": {"new": "Then this"}, "outbox": [outgoing]});
        std::fs::remove_dir_all(drafts::folder(&bench.home)).ok();
        let file = older_drafts::file(&bench.home);
        std::fs::write(&file, old.to_string()).expect("the old file");
        let folder = outbox::folder(&bench.home);
        let waits = |home: &Path| {
            let stores = stores_in(home).expect("the stores");
            (stores.outbox.waiting(gateway), file.exists())
        };
        let waiting = waits(&bench.home);
        assert_eq!(waiting, (0, true), "it doesn't say for which gateway");
        let link = bench.actor.board.link.clone().expect("a link");
        bench.actor.save(link.paired());
        assert_eq!(waits(&bench.home), (1, false));
        assert_eq!(bench.on_disk("new").as_deref(), Some("Then this"));
        Outbox::open(folder).forget_all();
        assert_eq!(waits(&bench.home).0, 0, "it's taken over only once");
    }

    #[test]
    fn an_answer_leaves_the_composer_once_the_page_sends_it_and_is_back_if_its_refused() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let key = thread.to_string();
        bench.show(thread);
        let on_disk = |bench: &Bench| bench.on_disk(&key);
        bench.say(thread, "Yes");
        let replies = |said: &Value| said["js"].as_str().is_some_and(|js| js.contains("reply"));
        assert!(bench.heard().iter().any(replies));
        assert_eq!(bench.typed(&key), Some("Yes"), "the page hasn't sent it");
        let answers =
            json!({"call": "answer", "question": question, "text": "Yes", "typed": "Yes"});
        says(&mut bench, thread, answers);
        assert_eq!((bench.typed(&key), on_disk(&bench)), (None, None));
        let its =
            std::fs::read_to_string(meh_client::answers::file(&bench.home)).expect("it's kept");
        assert!(its.contains("Yes"));
        let take = json!({"heard": "take", "key": key, "words": "Yes"});
        assert!(bench.heard().contains(&take));

        bench.say(thread, "And this");
        assert!(!bench.heard().iter().any(replies), "one at a time");
        bench.happens();
        assert_eq!(bench.typed(&key), Some("And this"), "it can wait");
        bench.cant_answer(thread);
        assert_eq!(bench.typed(&key), Some("Yes\n\nAnd this"));
        assert_eq!(on_disk(&bench).as_deref(), Some("Yes\n\nAnd this"));
        let heard = bench.heard();
        let back = json!({"heard": "put_back", "key": key, "words": "Yes"});
        assert!(heard.contains(&back));
        assert!(heard.iter().any(|said| said["heard"] == "trouble"));
    }

    #[test]
    fn a_choice_leaves_what_was_typed_in_the_composer() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        bench.show(thread);
        bench.say(thread, "the password is hunter2");
        let tapped = json!({"call": "answer", "question": question, "text": "Yes"});
        says(&mut bench, thread, tapped);
        let typed = bench.typed(&thread.to_string());
        assert_eq!(typed, Some("the password is hunter2"));
    }

    #[test]
    fn a_thread_you_see_is_read_once_and_one_behind_the_sidebar_isnt() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        let is_read = |bench: &mut Bench, seq| {
            bench.actor.board.index.beneath(|index| {
                let listed = index.threads.get_mut(&thread);
                listed.expect("it's there").summary.unread = Some(seq);
            });
            bench.flush();
            !bench.is_unread(thread)
        };
        assert!(!is_read(&mut bench, 1), "the app isn't in front");
        bench.ask(json!({"ask": "covered", "on": true}));
        bench.ask(json!({"ask": "in_front"}));
        assert!(!is_read(&mut bench, 1), "the sidebar is over it");
        bench.ask(json!({"ask": "covered", "on": false}));
        assert!(is_read(&mut bench, 1));
        assert!(is_read(&mut bench, 4), "what came since");
        bench.ask(json!({"ask": "in_back"}));
        assert!(!is_read(&mut bench, 5));
    }

    #[test]
    fn it_keeps_the_gateways_answer_about_reports_until_it_forgets_the_gateway() {
        let mut bench = bench();
        let kept = bench.home.join("diagnostics.json");
        let shares = |share| {
            let mut state = meh_link::shared::State::default();
            state.diagnostics.share = Some(share);
            state.install = Some(Uuid::from_u128(7));
            Told::News(News::State {
                state: Box::new(state),
                questions: vec![],
                may_answer: Default::default(),
                views: None,
            })
        };
        for share in [true, false] {
            bench.actor.told(shares(share));
            let saved = std::fs::read(&kept).expect("it's kept");
            let saved: Value = serde_json::from_slice(&saved).expect("JSON");
            assert_eq!(saved["share"], share);
            assert_eq!(saved["install"], Uuid::from_u128(7).to_string());
        }
        bench.actor.finished(Done::Forgot(None));
        assert!(!kept.exists());
    }

    #[test]
    fn its_back_before_the_list_comes_if_it_has_one() {
        let mut bench = bench();
        let index = Box::default();
        bench.actor.told(Told::News(News::All { index }));
        let comes_back = |bench: &mut Bench| {
            bench.actor.told(Told::Offline("nothing answered".into()));
            assert!(matches!(bench.actor.standing, Standing::Offline(_)));
            bench.actor.told(Told::Reached);
        };
        comes_back(&mut bench);
        assert!(bench.actor.standing == Standing::Online);
        bench.actor.board.starts_over();
        comes_back(&mut bench);
        assert!(bench.actor.standing == Standing::Connecting);
    }

    #[test]
    fn a_suspended_phone_says_so_and_not_that_the_gateway_is_away() {
        let mut bench = bench();
        let index = Box::default();
        bench.actor.told(Told::News(News::All { index }));
        bench.heard();
        let thread = bench.thread(None);
        let summary = bench.actor.board.index.threads[&thread].summary.clone();
        let mut copy = meh_client::copies::Copy::starting(summary);
        copy.events.push(meh_proto::event::Event {
            seq: 1,
            at_ms: 1,
            kind: meh_proto::event::EventKind::note("For its eyes only".to_owned()),
        });
        bench.actor.copies.keep(thread, copy);
        assert!(bench.actor.copies.open(thread).0.is_some());
        bench.actor.told(Told::Suspended("it's suspended".into()));
        assert!(bench.actor.copies.open(thread).0.is_none());
        let heard = bench.heard();
        let said = heard.iter().find(|said| said["heard"] == "standing");
        let said = said.expect("how it stands");
        assert_eq!(said["standing"], "suspended");
        let why = said["why"].as_str().expect("a way back");
        assert!(why.starts_with("Resume it in another app"), "{why}");
        bench.actor.told(Told::Reached);
        assert!(bench.actor.standing == Standing::Online, "it was resumed");
    }

    #[test]
    fn the_devices_say_how_old_they_are_while_the_gateway_is_away() {
        let mut bench = bench();
        let index = Box::default();
        bench.actor.told(Told::News(News::All { index }));
        let view = |bench: &mut Bench| {
            bench.actor.flush();
            let heard = bench.heard().into_iter();
            let mut views = heard.filter(|said| said["heard"] == "view");
            let view = views.next_back().expect("a view");
            ["devices_say", "devices_are_old"].map(|what| view[what].clone())
        };
        assert_eq!(view(&mut bench), [json!(""), json!(false)]);
        bench.actor.a_minute_passes();
        assert!(!bench.actor.dirty, "nothing gets older");
        bench.actor.told(Told::Offline("nothing answered".into()));
        assert_eq!(view(&mut bench), [json!("As of just now"), json!(true)]);
        bench.actor.a_minute_passes();
        assert!(bench.actor.dirty, "it's older now");
    }

    #[test]
    fn a_page_thats_open_says_so_when_the_gateway_goes_away() {
        let mut bench = bench();
        let index = Box::default();
        bench.actor.told(Told::News(News::All { index }));
        bench.ask(json!({"ask": "history", "on": true}));
        bench.actor.flush();
        bench.heard();
        bench.actor.told(Told::Offline("nothing answered".into()));
        assert!(bench.actor.dirty);
        bench.actor.flush();
        let heard = bench.heard();
        let view = heard.iter().find(|said| said["heard"] == "view");
        let words = view.expect("a view")["history"]["ends_with"].as_str();
        assert!(words.is_some_and(|words| words.starts_with("Can't reach ")));
    }

    #[test]
    fn usage_is_followed_until_neither_its_page_nor_the_sheet_shows_it() {
        let mut bench = bench();
        let mut shows = |by, on| {
            bench.ask(json!({"ask": "usage", "by": by, "on": on}));
            bench.actor.usage.is_some()
        };
        assert!(shows("page", true));
        assert!(shows("sheet", true));
        assert!(shows("sheet", false), "the page is still there");
        assert!(!shows("page", false));
    }

    #[test]
    fn leaving_answers_once_its_reports_are_gone() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 7, "ask": "leaving"}));
        assert_eq!(said["error"], Value::Null);
    }

    #[test]
    fn a_message_that_arrives_before_the_first_flush_still_clears_the_waiting_count() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.actor.board.is_cut_off();
        let message = bench
            .actor
            .board
            .write(thread, vec![Block::text("queued")])
            .expect("a message");
        bench.actor.set_standing(Standing::Connecting);
        bench.actor.board.has_arrived(message);
        bench.actor.settle();
        bench.actor.flush();
        let counts: Vec<_> = bench
            .heard()
            .iter()
            .filter_map(|said| said["outbox_waiting"].as_u64())
            .collect();
        assert_eq!(counts, [1, 0]);
    }

    #[test]
    fn look_again_wakes_the_stream_while_locked_and_reports_reachability_details() {
        let mut bench = bench();
        bench
            .actor
            .set_standing(Standing::Offline("nothing answered".into()));
        bench.heard();
        bench.actor.ask(Asked {
            id: None,
            ask: Ask::InBack,
        });
        bench.actor.ask(Asked {
            id: None,
            ask: Ask::FallsAsleep,
        });
        assert!(bench.actor.news.is_none());
        bench.actor.ask(Asked {
            id: None,
            ask: Ask::Lock,
        });
        bench.actor.ask(Asked {
            id: Some(11),
            ask: Ask::LookAgain,
        });
        assert!(bench.actor.news.is_some());
        let heard = bench.heard();
        assert!(
            heard
                .iter()
                .any(|it| it["heard"] == "reply" && it["id"] == 11)
        );

        let thread = bench.thread(None);
        bench.actor.board.is_cut_off();
        let wrote = bench.actor.board.write(
            thread,
            vec![Block::Text {
                text: "queued".into(),
            }],
        );
        assert!(wrote.is_some());
        bench.actor.settle();
        bench.actor.flush();
        let standing = bench
            .heard()
            .into_iter()
            .rev()
            .find(|it| it["heard"] == "standing")
            .expect("standing update");
        assert_eq!(standing["outbox_waiting"], 1);
        assert!(standing["address"].is_string());
    }

    fn showing(bench: &mut Bench, content: &Value) -> ThreadId {
        let thread = bench.thread(None);
        bench.show_with(thread, content);
        thread
    }

    fn says(bench: &mut Bench, thread: ThreadId, said: Value) {
        let mut said = said;
        (said["token"], said["thread"]) = (json!(bench.token), json!(thread));
        bench.ask(json!({"ask": "page_said", "said": said}));
    }

    #[test]
    fn the_phone_hears_when_back_closes_something_in_the_conversation() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        bench.actor.settle();
        bench.heard();
        let mut hears = |on: Option<bool>| {
            if let Some(on) = on {
                says(&mut bench, thread, json!({"call": "closable", "on": on}));
            } else {
                bench.ask(json!({"ask": "close"}));
            }
            bench.actor.settle();
            let heard = bench.heard().into_iter();
            let told = heard.filter(|said| said["heard"] == "can_dismiss");
            told.map(|said| said["on"] == true).collect::<Vec<_>>()
        };
        assert_eq!(hears(Some(true)), [true]);
        assert_eq!(hears(Some(true)), [false; 0]);
        assert_eq!(hears(Some(false)), [false]);
        assert_eq!(hears(Some(true)), [true]);
        assert_eq!(hears(None), [false], "leaving the thread closes it too");
    }

    #[test]
    fn a_block_you_copy_reaches_the_phone() {
        let mut bench = bench();
        let content = json!([
            {"type": "text", "text": "cargo test"},
            {"type": "image", "mime": "image/png", "data": {"base64": "aGk="}, "name": "shot"},
        ]);
        let thread = showing(&mut bench, &content);
        let mut does = |call: &str, index: usize| {
            let block = json!({"seq": 1, "index": index});
            says(&mut bench, thread, json!({"call": call, "block": block}));
            let heard = meh_testing::next_from(&bench.heard);
            serde_json::from_str::<Value>(&heard).expect("JSON")
        };
        let text = json!({"heard": "copy", "text": "cargo test"});
        assert_eq!(does("copyBlock", 0), text);
        let mut picture = does("copyBlock", 1);
        let path = picture["picture"].take();
        let is_it = json!({"heard": "copy", "mime": "image/png", "picture": null});
        assert_eq!(picture, is_it);
        assert_eq!(std::fs::read(path.as_str().unwrap()).unwrap(), b"hi");
    }

    #[test]
    fn a_file_shows_or_comes_to_the_phone_to_be_saved() {
        const FILES: &str = "/home/dana/.meh/files/";
        let trial = trial();
        let mock = json!({"id": 1, "ask": "mock", "scenario": "typical", "instant": true});
        assert_eq!(trial.answer_to(mock)["error"], Value::Null);
        let view = trial.hear("view");
        let mut threads = view["threads"].as_object().expect("threads").iter();
        let (thread, _) = threads
            .find(|(_, its)| its["title"] == "Fix the session timeout banner")
            .expect("a thread on a device that's there");
        let asks = |id: u64, ask: &str, name: &str| {
            let path = format!("{FILES}{name}");
            trial.answer_to(json!({"id": id, "ask": ask, "thread": thread, "path": path}))
        };
        trial.phone.ask(&json!({"ask": "in_front"}).to_string());
        let list = json!({"ask": "list", "thread": thread});
        trial.phone.ask(&list.to_string());
        let list = trial.hear("overview");
        assert_eq!(list["panels"][1]["name"], "Files");
        let files = list["panels"][1]["panel"].clone();
        let looks = |name: &str| {
            let at = json!({"file": format!("{FILES}{name}")}).to_string();
            let look = json!({"ask": "look", "thread": thread, "panel": files, "at": at});
            trial.phone.ask(&look.to_string());
            loop {
                let said = trial.hear("look");
                if said["at"] == at && !said["view"].is_null() {
                    assert_eq!(said["saves"], format!("{FILES}{name}"));
                    break said["view"].clone();
                }
            }
        };

        assert_eq!(looks("notes.md")["view"], "code");
        assert_eq!(looks("mehd-linux-x64")["text"], "Can't show this one here.");
        assert_eq!(looks("banner.jpg")["view"], "picture");
        let shown = &asks(5, "picture", "banner.jpg")["ok"];
        assert_eq!(shown["mime"], "image/jpeg");
        assert!(Path::new(shown["picture"].as_str().unwrap()).exists());

        assert_eq!(asks(6, "save_file", "banner.jpg")["ok"], Value::Null);
        let save = trial.hear("save");
        assert_eq!(save["name"], "banner.jpg");
        let path = save["path"].as_str().expect("a path");
        assert!(Path::new(path).starts_with(&*trial.home));
        assert!(std::fs::metadata(path).expect("it's there").len() > 0);

        assert_eq!(asks(7, "save_file", "mehd-linux-x64")["ok"], Value::Null);
        let coming = loop {
            let said = trial.hear("savings");
            if said["savings"][0]["part"].as_f64() > Some(0.) {
                break said["savings"][0].clone();
            }
        };
        assert_eq!(coming["name"], "mehd-linux-x64");
        let words = coming["words"].as_str().expect("words");
        assert!(words.ends_with(" of 93 MB"), "{words}");
        let stop = json!({"id": 8, "ask": "stop_saving", "saving": coming["id"]});
        trial.phone.ask(&stop.to_string());
        while trial.hear("savings")["savings"] != json!([]) {}
    }

    #[test]
    fn a_block_you_save_waits_for_the_lock() {
        let mut bench = bench();
        let content = json!([
            {"type": "image", "mime": "image/png", "data": {"base64": "aGk="}, "name": "shot"},
        ]);
        let thread = showing(&mut bench, &content);
        let (done, mut finished) = unbounded_channel();
        bench.actor.done = done;
        let block = json!({"seq": 1, "index": 0});
        says(
            &mut bench,
            thread,
            json!({"call": "saveBlock", "block": block}),
        );
        let kept = finished.blocking_recv().expect("it's kept");
        bench.ask(json!({"ask": "choose_lock", "on": true}));
        bench.ask(json!({"ask": "lock"}));
        bench.actor.finished(kept);
        let saves = |bench: &Bench| {
            let mut heard = bench.heard();
            heard.retain(|said| said["heard"] == "save");
            heard
        };
        assert_eq!(saves(&bench), [] as [Value; 0]);
        bench.ask(json!({"ask": "unlock"}));
        let save = &saves(&bench)[0];
        assert_eq!(save["name"], "shot.png");
        let path = save["path"].as_str().expect("a path");
        assert_eq!(std::fs::read(path).expect("it's there"), b"hi");
    }

    #[test]
    fn a_pull_request_opens_the_way_a_link_does() {
        let mut bench = bench();
        let mut opens = |url: &str| {
            bench.ask(json!({"ask": "open_link", "url": url}));
            let mut heard = bench.heard();
            heard.retain(|said| said["heard"] == "open_link");
            heard
        };
        let outside = json!({"heard": "open_link", "url": "https://x.dev/pull/482"});
        assert_eq!(opens("https://x.dev/pull/482"), [outside]);
        assert_eq!(opens("file:///etc/passwd"), [] as [Value; 0]);
        assert_eq!(opens("javascript:alert(1)"), [] as [Value; 0]);
    }

    #[test]
    fn a_link_opens_outside_or_goes_to_its_thread() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        let other = bench.thread(None);
        let mut opens = |said: Value| {
            says(&mut bench, thread, said);
            bench.heard()
        };
        let link = |url: String| json!({"call": "openLink", "url": url});
        let outside = json!({"heard": "open_link", "url": "https://x.dev"});
        assert_eq!(opens(link("https://x.dev".into())), [outside]);
        assert_eq!(opens(link("file:///etc/passwd".into())), [] as [Value; 0]);
        let goes = json!({"heard": "go", "thread": other});
        let by_link = opens(link(meh_client::link_to(other)));
        assert_eq!(by_link, std::slice::from_ref(&goes));
        let subthread = json!({"call": "openPanel", "name": "thread", "detail": other});
        assert_eq!(opens(subthread), [goes]);
        let page = json!({"call": "openPanel", "name": "page", "detail": "http://127.0.0.1:3000"});
        let elsewhere = "Open that in meh on your computer";
        let trouble = json!({"heard": "trouble", "text": elsewhere});
        assert_eq!(opens(page), [trouble]);
        let old = ThreadId::made_at(9);
        let goes = json!({"heard": "go", "thread": old});
        let by_link = opens(link(meh_client::link_to(old)));
        assert_eq!(by_link, [goes], "it isn't on this phone's list");
    }

    #[test]
    fn a_deleted_thread_isnt_found_again() {
        let mut bench = bench();
        let old = bench.thread(None);
        let index = &mut bench.actor.board.index;
        let listed = index.beneath(|index| index.threads.remove(&old)).unwrap();
        let finds = |bench: &mut Bench, threads: meh_link::api::Threads| {
            bench.ask(json!({"ask": "jump", "typed": "login"}));
            let found = Ok(ThreadsFound { threads });
            bench.actor.finished(Done::Titles("login".into(), found));
            let mut heard = bench.heard().into_iter();
            let last = heard.rfind(|said| said["heard"] == "found");
            last.expect("it's told")["groups"].to_string()
        };
        let before = finds(&mut bench, [(old, listed)].into());
        assert!(before.contains(&old.to_string()), "{before}");
        bench.actor.board.hears(News::ThreadGone { thread: old });
        let after = finds(&mut bench, meh_link::api::Threads::new());
        assert!(!after.contains(&old.to_string()), "{after}");
    }

    impl Bench {
        fn happens(&mut self) {
            let happens = meh_testing::soon(self.happened.recv());
            let happened = self._runtime.block_on(happens).expect("it runs");
            self.actor.happened(happened);
            self.actor.settle();
        }

        fn cant_answer(&mut self, thread: ThreadId) {
            let answer = self.actor.board.answers().on_its_way(thread).cloned();
            let problem = Problem {
                what: "Couldn't answer".into(),
                why: "it was answered already".into(),
                again: None,
            };
            let answer = answer.expect("it's on its way");
            let words = answer.typed.as_deref().unwrap_or_default();
            self.actor.board.puts_back(&Of::Thread(thread), words);
            self.actor.not_answered(&answer, &problem);
        }

        fn page_comes(&mut self) {
            let came = meh_testing::soon(self.came.recv());
            let came = self._runtime.block_on(came).expect("it runs");
            self.actor.page.came(came, &self.actor.board);
        }

        fn isnt_going(&mut self, message: MessageId) {
            while self.actor.board.outbox().is_going(message) {
                self.happens();
            }
        }

        fn flush(&mut self) {
            self.actor.flush();
            self.actor.settle();
        }

        fn is_unread(&self, thread: ThreadId) -> bool {
            let threads = &self.actor.board.index.threads;
            threads[&thread].summary.unread.is_some()
        }
    }

    fn told_it_finished(bench: &mut Bench) {
        let thread = bench.thread(None);
        let is = json!({
            "id": "one", "thread": thread, "at_ms": 1, "came_ms": 1, "what": {"is": "finished"},
        });
        let is = serde_json::from_value(is).expect("a notification");
        bench.actor.board.index.beneath(|index| {
            let listed = index.threads.get_mut(&thread).expect("it's there");
            listed.summary.unread = Some(1);
            index.notifications.unread.insert(thread, is);
        });
    }

    fn viewed(bench: &mut Bench) -> Value {
        bench.flush();
        let heard = bench.heard();
        let view = heard.into_iter().rfind(|said| said["heard"] == "view");
        view.expect("a view")
    }

    #[test]
    fn reading_a_notification_shows_at_once_and_stays_when_the_gateway_is_away() {
        let mut bench = bench();
        told_it_finished(&mut bench);
        assert_eq!(viewed(&mut bench)["unread"][0]["icon"], "circle-check");
        bench.ask(json!({"ask": "read_notifications", "ids": ["one"]}));
        assert_eq!(viewed(&mut bench)["unread"], json!([]));
        bench.happens();
        bench.flush();
        assert!(bench.actor.board.index.notifications.unread.is_empty());
    }

    #[test]
    fn clearing_every_notification_shows_at_once() {
        let mut bench = bench();
        told_it_finished(&mut bench);
        bench.ask(json!({"ask": "history", "on": true}));
        let history = &viewed(&mut bench)["history"];
        assert_eq!(history["days"][0]["lines"][0]["id"], "one");
        assert_eq!(history["can_clear"], true);
        bench.ask(json!({"ask": "clear_notifications", "ids": ["one"]}));
        let view = viewed(&mut bench);
        assert_eq!(view["unread"], json!([]));
        assert_eq!(view["history"]["days"], json!([]));
        assert_eq!(view["history"]["can_clear"], false);
    }

    #[test]
    fn a_security_entry_opens_and_is_read_with_one_tap() {
        let mut bench = bench();
        let flag = json!({"id": "a", "at_ms": 5, "times": 1, "flag": {
            "title": "The skill ship was changed", "icon": "files", "did": "Put back",
            "on": DeviceId::made_at(1),
        }});
        let flag: meh_link::api::flags::FlagEntry = serde_json::from_value(flag).unwrap();
        bench.actor.board.index.beneath(|index| {
            index.notifications.flags = vec![flag];
        });
        let view = viewed(&mut bench);
        let line = &view["unread"][0];
        assert_eq!(
            (&line["icon"], &line["in_short"]),
            (&json!("file-diff"), &json!("Put back"))
        );
        assert_eq!(line["takes_a_click"], true);
        bench.ask(json!({"ask": "history", "on": true, "security": true}));
        assert_eq!(viewed(&mut bench)["history"]["is_security"], true);
        bench.ask(json!({"ask": "turn_security", "entry": "a"}));
        assert_eq!(viewed(&mut bench)["unread"], json!([]));
    }

    #[test]
    fn an_archived_thread_goes_at_once_and_stays_when_the_gateway_is_away() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        bench.heard();
        let project = bench.actor.board.index.threads[&thread].project;
        let is_archived = |bench: &Bench| sidebar::is_archived(&bench.actor.board.index, thread);
        bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "archive"}}));
        assert!(is_archived(&bench));
        assert!(
            bench
                .heard()
                .contains(&json!({"heard": "left", "project": project}))
        );
        bench.happens();
        assert!(is_archived(&bench));
        assert!(!bench.heard().iter().any(|said| said["heard"] == "trouble"));
    }

    #[test]
    fn archiving_another_thread_leaves_the_open_one_where_it_is() {
        let mut bench = bench();
        showing(&mut bench, &json!([]));
        let other = bench.thread(None);
        bench.heard();
        bench.ask(json!({"ask": "tell", "thread": other, "command": {"do": "archive"}}));
        assert!(sidebar::is_archived(&bench.actor.board.index, other));
        assert!(!bench.heard().iter().any(|said| said["heard"] == "left"));
    }

    #[test]
    fn an_open_thread_you_mark_as_unread_stays_so_until_you_come_back_to_it() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        bench.actor.standing = Standing::Online;
        bench.ask(json!({"ask": "in_front"}));
        let marks = |bench: &mut Bench, what: &str| {
            bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": what}}));
            bench.flush();
        };
        marks(&mut bench, "unread");
        assert!(bench.is_unread(thread));
        let shown = &viewed(&mut bench)["threads"][thread.to_string()];
        assert_eq!(
            shown["marks"],
            json!({"do": "read", "words": "Mark as read"})
        );
        marks(&mut bench, "read");
        assert!(!bench.is_unread(thread));
        marks(&mut bench, "unread");
        bench.ask(json!({"ask": "covered", "on": true}));
        bench.flush();
        assert!(bench.is_unread(thread));
        bench.ask(json!({"ask": "covered", "on": false}));
        bench.flush();
        assert!(!bench.is_unread(thread));
    }

    #[test]
    fn stopping_a_thread_sends_a_stop_command_and_reports_if_that_fails() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        bench.heard();
        bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "stop"}}));
        let heard = bench.heard();
        let said = heard.iter().find(|said| said["heard"] == "reply").unwrap();
        assert_eq!(said["ok"], Value::Null);
        bench.happens();
        let trouble = bench.trouble();
        assert!(trouble.starts_with("Couldn't stop"), "{trouble}");
    }

    #[test]
    fn sending_right_after_stopping_does_not_mark_the_message_as_queued() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        bench.actor.board.index.beneath(|index| {
            let listed = index.threads.get_mut(&thread).unwrap();
            listed.changes(|summary| {
                let _ = summary.apply(&meh_proto::event::Event {
                    seq: 2,
                    at_ms: 2,
                    kind: meh_proto::event::EventKind::TurnStarted,
                });
            });
        });
        bench.heard();
        bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "stop"}}));
        bench.say(thread, "Try another way");
        let rows = bench.actor.board.unsent(thread);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].queued);
    }

    #[test]
    fn a_folded_thread_stays_folded_until_the_phone_is_forgotten() {
        let mut bench = bench();
        let top = bench.thread(None);
        let child = bench.thread(None);
        bench.actor.board.index.beneath(|index| {
            let project = index.threads[&top].project;
            let listed = index.threads.get_mut(&child).expect("it's there");
            listed.project = project;
            listed.changes(|its| {
                its.parent = Some(top);
                its.pretend("running", true);
            });
            let shared = meh_link::shared::Project::default();
            index.state.projects.insert(project, shared);
        });
        let rows = |bench: &mut Bench| {
            bench.actor.flush();
            let mut heard = bench.heard().into_iter();
            let mut view = heard.rfind(|said| said["heard"] == "view").expect("a view");
            view["sections"][0]["rows"].take()
        };
        let shown = rows(&mut bench);
        assert_eq!(shown.as_array().map(Vec::len), Some(2));
        assert_eq!(
            (&shown[0]["can_fold"], &shown[0]["folded"]),
            (&json!(true), &json!(false))
        );

        bench.ask(json!({"ask": "fold", "thread": top}));
        let shown = rows(&mut bench);
        assert_eq!(shown.as_array().map(Vec::len), Some(1));
        assert_eq!(
            (&shown[0]["folded"], &shown[0]["state"]),
            (&json!(true), &json!("working"))
        );
        let kept = Folded::load(folded::file(&bench.home));
        assert_eq!(kept.threads(), &BTreeSet::from([top]));

        bench.actor.finished(Done::Forgot(None));
        assert!(!folded::file(&bench.home).exists());
    }

    #[test]
    fn whats_known_shows_while_connecting_and_goes_with_the_gateway() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench
            .actor
            .board
            .hears(News::NotificationsSeen { at_ms: 1 });
        let view = viewed(&mut bench);
        assert_eq!(view["synced"], true);

        let starts_again = |bench: &mut Bench| {
            let paired = bench.actor.board.link.as_ref().unwrap().paired().clone();
            bench.actor.board.finish_keeping();
            let mut stores = stores_in(&bench.home).unwrap();
            stores.local = bench.actor.board.local().clone();
            bench.actor.board.swap_stores(stores);
            bench.actor.connect(paired);
            viewed(bench)
        };
        let view = starts_again(&mut bench);
        assert_eq!(view["synced"], false);
        assert!(view["threads"][thread.to_string()].is_object());

        bench.actor.told(Told::News(News::All {
            index: Box::default(),
        }));
        let view = viewed(&mut bench);
        assert_eq!(view["synced"], true);
        assert_eq!(view["sections"], json!([]));

        bench.thread(None);
        let paired = bench.actor.board.link.as_ref().unwrap().paired().clone();
        bench.actor.finished(Done::Forgot(None));
        bench.actor.connect(paired);
        assert_eq!(viewed(&mut bench)["threads"], json!({}));
    }

    #[test]
    fn a_thread_whose_device_is_off_says_so_or_shows_what_it_has() {
        assert_eq!(waits(Waiting::Offline, false), "offline");
        assert_eq!(waits(Waiting::Offline, true), "away", "what was read stays");
        assert_eq!(waits(Waiting::Loading, false), "loading");
        assert_eq!(waits(Waiting::Loading, true), "no");
    }

    #[test]
    fn what_an_agent_has_open_is_followed_while_you_see_its_card() {
        let mut bench = bench();
        showing(&mut bench, &json!([]));
        bench.actor.in_front = true;
        bench.actor.settle();
        assert_eq!(bench.actor.screens.of(), None);

        let thread = bench.thread(None);
        let summary = bench.actor.board.index.threads[&thread].summary.clone();
        let mut copy = meh_client::copies::Copy::starting(summary);
        let used = json!({
            "seq": 1, "at_ms": 1, "kind": "screen_used",
            "by": "browser", "id": "a", "title": "To-dos", "content": [],
        });
        copy.events
            .push(serde_json::from_value(used).expect("an event"));
        bench.actor.copies.keep(thread, copy);
        bench.actor.page.open(&bench.actor.board, thread, None);
        bench.is_ready();
        bench.actor.settle();
        assert_eq!(bench.actor.screens.of(), Some(thread));

        let open = OnScreen {
            by: "browser".into(),
            id: "a".into(),
            title: "To-dos".into(),
            ..OnScreen::default()
        };
        bench.heard();
        bench.actor.has_open(thread, vec![open.clone()]);
        let heard = bench.heard();
        let told = json!({"heard": "screens", "thread": thread, "open": [open]});
        assert!(heard.contains(&told), "{heard:?}");

        let device = bench.actor.board.index.threads[&thread].worker;
        let works = |but: Value| News::ExtensionIs {
            extension: "browser".to_owned(),
            state: serde_json::from_value(
                json!({"on": {device.to_string(): {"is": "ready", "but": but}}}),
            )
            .unwrap(),
        };
        for (but, lacks) in [
            (json!({"what": "Slow"}), json!("Slow")),
            (Value::Null, Value::Null),
        ] {
            bench
                .actor
                .board
                .index
                .beneath(|index| index.apply(works(but)));
            bench.actor.settle();
            let heard = bench.heard();
            let told = heard.iter().find(|it| it["heard"] == "screens").unwrap();
            assert_eq!(told["open"][0]["lacks"], lacks);
            bench.actor.settle();
            assert!(bench.heard().iter().all(|it| it["heard"] != "screens"));
        }

        let screen = json!({"by": "browser", "id": "a"});
        says(
            &mut bench,
            thread,
            json!({"call": "openScreen", "screen": screen}),
        );
        let opens =
            json!({"heard": "open_panel", "thread": thread, "panel": "screen", "at": screen});
        assert_eq!(bench.heard(), [opens]);

        bench.ask(json!({
            "ask": "watch", "id": 4, "watching": 7, "thread": thread, "screen": screen, "takes_video": true,
        }));
        bench.ask(json!({
            "ask": "use_screen", "id": 5, "thread": thread, "screen": screen, "inputs": [{"do": "text", "text": "hi"}],
        }));
        for said in bench.heard() {
            assert!(said["error"].is_null(), "{said}");
        }

        bench.ask(json!({"ask": "in_back"}));
        bench.actor.settle();
        assert_eq!(bench.actor.screens.of(), None);
    }

    #[test]
    fn what_you_tap_goes_with_your_note_and_the_note_is_kept_until_its_sent() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        let which = (thread, "browser".to_owned(), "a".to_owned());
        let open = OnScreen {
            by: "browser".into(),
            id: "a".into(),
            points: true,
            ..OnScreen::default()
        };
        bench.actor.has_open(thread, vec![open]);
        let does_on = |bench: &Bench, does: Value| {
            let does = serde_json::from_value(does).unwrap();
            bench.actor.screens.glass().does(does, Instant::now())
        };
        let on_glass = |bench: &Bench, does: Value| {
            does_on(bench, does);
            json!(bench.actor.screens.glass().drawn(Instant::now()))
        };
        on_glass(
            &bench,
            json!({"do": "opens", "thread": thread, "by": "browser", "id": "a"}),
        );
        on_glass(
            &bench,
            json!({"do": "takes_room", "width": 400, "height": 400}),
        );
        on_glass(&bench, json!({"do": "shows", "width": 400, "height": 400}));
        on_glass(&bench, json!({"do": "switches", "to": "annotate"}));
        let taps = |bench: &mut Bench, said: &str| {
            let wants = does_on(bench, json!({"do": "taps", "x": 9, "y": 9}));
            let [FromGlass::AsksAbout(at)] = wants[..] else {
                panic!("it asks one thing: {wants:?}");
            };
            let in_turn = InTurn {
                viewer: 1,
                number: 1,
            };
            let said = Ok(Some(Said::Words(said.to_owned())));
            let answered = Done::UsedScreen(which.clone(), in_turn, Some(at), said);
            bench.actor.finished(answered);
            on_glass(bench, json!({"do": "goes"}))["note"].clone()
        };
        assert_eq!(taps(&mut bench, "button \"Buy\"")["name"], "Buy");
        bench.ask(json!({"ask": "write_note", "thread": thread, "text": "Make it"}));
        on_glass(&bench, json!({"do": "closes"}));
        let again = taps(&mut bench, "button \"Buy\"");
        assert_eq!(again["text"], "Make it");
        assert_eq!(taps(&mut bench, "text \"$38\"")["role"], "2 things");

        bench.ask(json!({"ask": "send_note", "thread": thread, "text": " Make it blue "}));
        let going = bench.actor.board.waiting();
        assert_eq!(going, 1);
        assert_eq!(on_glass(&bench, json!({"do": "goes"}))["note"], Value::Null);
        assert_eq!(bench.actor.board.drafts().text(&Of::note(thread)), "");
        bench.ask(json!({"ask": "send_note", "thread": thread, "text": "Make it blue"}));
        assert_eq!(bench.actor.board.waiting(), 1, "it goes only once");
    }

    #[test]
    fn what_only_a_computer_can_do_says_so() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        says(&mut bench, thread, json!({"call": "changeLimit"}));
        let trouble = bench.trouble();
        assert!(trouble.contains("on your computer"), "{trouble}");
        says(&mut bench, thread, json!({"call": "signIn"}));
        let heard = bench.heard();
        let sign_in = heard
            .iter()
            .find(|said| said["heard"] == "sign_in")
            .expect("sign_in");
        assert!(sign_in["profile"].is_string());
        assert!(sign_in["device"].is_string());
    }

    #[test]
    fn an_account_set_up_on_its_device_is_looked_for_there_and_never_opens_the_sheet() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        let device = bench.gateway();
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        bench.actor.board.link = Some(mock.link(bench.actor.runtime.clone()));
        bench.actor.board.index.beneath(|index| {
            let listed = index.threads.get_mut(&thread).expect("it's there");
            listed.worker = device;
            let profile = listed.summary.profile;
            let its = json!({
                "name": "Bedrock", "harness": "claude_code",
                "account": {"type": "on_device", "way": "bedrock"},
            });
            let its = serde_json::from_value(its).expect("a profile");
            index.state.profiles.insert(profile, its);
        });
        bench.heard();
        says(&mut bench, thread, json!({"call": "signIn"}));
        let runtime = bench.actor.runtime.clone();
        let heard = runtime.block_on(meh_testing::until(
            async || bench.heard(),
            |heard| heard.iter().any(|said| said["heard"] == "trouble"),
        ));
        assert!(!heard.iter().any(|said| said["heard"] == "sign_in"));
    }

    fn answers(thread: ThreadId, question: QuestionId, text: &str) -> Value {
        json!({"ask": "answer", "thread": thread, "question": question, "text": text})
    }

    #[test]
    fn an_old_notification_never_answers_what_the_thread_asks_now() {
        let mut bench = bench();
        let (before, now) = (QuestionId::made_at(1), QuestionId::made_at(2));
        let thread = bench.thread(Some(now));
        bench.ask(answers(thread, before, "Yes"));
        assert!(!bench.actor.board.answers().is_going(now));
        assert_eq!(bench.typed(&thread.to_string()), Some("Yes"));
        bench.ask(json!({"ask": "answer", "thread": thread, "text": "No"}));
        assert!(!bench.actor.board.answers().is_going(now), "it can't tell");
    }

    #[test]
    fn an_alert_offers_only_the_choices_of_what_its_thread_asks_now() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let mut alerts = |change: fn(&mut Summary)| {
            bench.actor.board.index.beneath(|index| {
                let listed = index.threads.get_mut(&thread).expect("it's there");
                listed.changes(change);
            });
            bench.actor.told(Told::News(News::Alert {
                thread,
                why: Why::NeedsYou,
                text: "Which?".into(),
                threads: vec![],
            }));
            let heard = bench.heard().into_iter();
            let mut alerts = heard.filter(|said| said["heard"] == "alert");
            let alert = alerts.next().expect("it's heard at once");
            ["question", "choices"].map(|what| alert[what].clone())
        };
        let choices = |it: &mut Summary| it.choices = vec!["Now".into()];
        let asks = [json!(question), json!(["Now"])];
        assert_eq!(alerts(choices), asks);
        let signed_out = |it: &mut Summary| it.sign_in = Some("Sign in".into());
        assert_eq!(alerts(signed_out), [json!(null), json!([])]);
        let out_of_turns = |it: &mut Summary| {
            (it.sign_in, it.question) = (None, None);
            it.waits_for_you = Some(WaitsForYou::OutOfTurns);
        };
        assert_eq!(alerts(out_of_turns), [json!(null), json!([])]);
    }

    #[test]
    fn threads_that_finished_together_are_one_alert_about_all_of_them() {
        let mut bench = bench();
        let threads = [1, 2].map(ThreadId::made_at);
        bench.actor.told(Told::News(News::Alert {
            thread: threads[0],
            why: Why::Finished,
            text: "Fix it, Try it".into(),
            threads: threads.to_vec(),
        }));
        let heard = bench.heard();
        let alert = heard.iter().find(|said| said["heard"] == "alert");
        let alert = alert.expect("it's heard");
        assert_eq!(alert["threads"], json!(threads));
        assert_eq!(alert["title"], "2 threads finished");
        assert_eq!(alert["text"], "Fix it, Try it");
    }

    #[test]
    fn an_alert_flushes_unread_before_ringing() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let note = meh_link::api::notifications::Notification {
            id: "n1".into(),
            thread,
            what: meh_link::api::notifications::Happened::NeedsYou {
                text: "Which?".into(),
                sign_in: false,
            },
            at_ms: 1,
            came_ms: 1,
            read_ms: None,
        };
        bench.actor.told(Told::News(News::Notified {
            thread,
            notification: Some(Box::new(note)),
        }));
        bench.actor.settle();
        bench.actor.told(Told::News(News::Alert {
            thread,
            why: Why::NeedsYou,
            text: "Which?".into(),
            threads: vec![],
        }));
        let heard = bench.heard();
        let view_at = heard
            .iter()
            .position(|said| {
                said["heard"] == "view"
                    && said["unread"]
                        .as_array()
                        .is_some_and(|all| all.iter().any(|row| row["thread"] == json!(thread)))
            })
            .expect("a view with the unread notification");
        let alert_at = heard
            .iter()
            .position(|said| said["heard"] == "alert")
            .expect("the alert");
        assert!(view_at < alert_at, "view must arrive before alert");
    }

    #[test]
    fn an_answer_from_a_notification_that_failed_is_in_the_composer() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let key = thread.to_string();
        bench.ask(answers(thread, question, "Yes"));
        assert_eq!(bench.typed(&key), None);
        bench.ask(answers(thread, question, "No"));
        assert_eq!(bench.typed(&key), Some("No"), "one at a time");
        bench.cant_answer(thread);
        assert_eq!(bench.typed(&key), Some("Yes\n\nNo"));
    }

    #[test]
    fn an_answer_from_a_notification_leaves_what_you_were_writing() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let key = thread.to_string();
        bench.ask(json!({"ask": "draft", "key": key, "text": "Yes, and more"}));
        bench.ask(answers(thread, question, "Yes"));
        assert!(bench.actor.board.answers().is_going(question));
        assert_eq!(bench.typed(&key), Some("Yes, and more"));
    }

    #[test]
    fn an_answer_to_a_phone_that_sleeps_wakes_it_and_waits_until_its_back() {
        let mut bench = bench();
        let _inside = bench._runtime.handle().clone();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        bench.ask(json!({"ask": "in_back"}));
        bench.ask(json!({"ask": "falls_asleep"}));
        bench.ask(answers(thread, question, "Yes"));
        assert!(bench.actor.news.is_some(), "it listens again");
        assert!(!bench.actor.board.answers().is_going(question));
        let index = Box::new(bench.actor.board.index.clone());
        bench.actor.told(Told::News(News::All { index }));
        assert!(bench.actor.board.answers().is_going(question));
    }

    fn just_started() -> (Bench, ThreadId, QuestionId, Told) {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let index = Box::new(bench.actor.board.index.clone());
        bench.actor.board.hears(News::All {
            index: Box::default(),
        });
        bench.actor.has_synced = false;
        bench.actor.standing = Standing::Connecting;
        (bench, thread, question, Told::News(News::All { index }))
    }

    #[test]
    fn an_answer_to_a_phone_that_just_started_goes_once_it_knows_the_question() {
        let (mut bench, thread, question, all) = just_started();
        let key = thread.to_string();
        bench.ask(answers(thread, question, "Yes"));
        assert!(!bench.heard().iter().any(|said| said["heard"] == "reply"));
        let kept = bench.on_disk(&key);
        assert_eq!(
            kept.as_deref(),
            Some("Yes"),
            "it's kept if the phone stops here"
        );
        bench.actor.told(Told::Offline("no network".into()));
        assert!(!bench.actor.board.answers().is_going(question));
        bench.actor.told(all);
        assert!(bench.actor.board.answers().is_going(question));
        assert_eq!(bench.typed(&key), None);
    }

    #[test]
    fn an_answer_that_waited_is_yours_to_send_if_its_no_longer_asked_or_you_changed_it() {
        let (mut bench, thread, _, all) = just_started();
        let key = thread.to_string();
        bench.ask(answers(thread, QuestionId::made_at(9), "Yes"));
        bench.actor.told(all);
        assert_eq!(bench.typed(&key), Some("Yes"));
        let heard = bench.heard();
        let reply = heard.iter().find(|said| said["heard"] == "reply");
        assert!(reply.expect("a reply")["error"].is_string());

        let (mut bench, thread, question, all) = just_started();
        let key = thread.to_string();
        bench.ask(answers(thread, question, "Yes"));
        bench.ask(json!({"ask": "draft", "key": key, "text": "No"}));
        bench.actor.told(all);
        assert!(!bench.actor.board.answers().is_going(question));
        assert_eq!(bench.typed(&key), Some("No"));
    }

    #[test]
    fn an_alert_you_tap_while_the_phone_starts_signs_in_once_it_knows_the_account() {
        let mut bench = bench();
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(bench.actor.runtime.clone());
        let index = bench.actor.runtime.block_on(link.index());
        let index = index.expect("an index");
        let mut all = meh_client::sign_ins::wanted(&index);
        let to = all.next().unwrap();
        let alert = || Told::News(News::SignInAlert { to });
        let all = || {
            Told::News(News::All {
                index: Box::new(index.clone()),
            })
        };
        bench.actor.told(all());
        bench.actor.told(alert());
        let heard = bench.heard();
        let alert = heard.iter().find(|said| said["heard"] == "sign_in_alert");
        let alert = alert.expect("an alert");
        assert_eq!(alert["title"], "Sign in to Work Claude on studio");

        bench.actor.has_synced = false;
        bench.ask(json!({"ask": "sign_in", "to": alert["to"]}));
        let asks = |bench: &mut Bench| {
            let heard = bench.heard().into_iter();
            heard.filter(|said| said["heard"] == "sign_in").count()
        };
        assert_eq!(asks(&mut bench), 0);
        bench.actor.told(all());
        assert_eq!(asks(&mut bench), 1);
        bench.actor.told(all());
        assert_eq!(asks(&mut bench), 0, "it asks once");
    }

    #[test]
    fn the_sheet_follows_the_one_sign_in_to_an_agent() {
        let mut bench = bench();
        let (profile, device) = (ProfileId::made_at(5), DeviceId::made_at(2));
        let news = |is: AgentSignInIs| {
            Told::News(News::AgentSignIn {
                profile,
                is: Some(Listed {
                    run: 7,
                    device,
                    harness: Harness::IN_MEH[0],
                    terminal: None,
                    is,
                }),
            })
        };
        let open = |codes_refused| AgentSignInIs::Open {
            url: "https://claude.ai/oauth".into(),
            code: None,
            codes_refused,
        };
        let stages = |bench: &mut Bench| -> Vec<Value> {
            let heard = bench.heard().into_iter();
            heard
                .filter(|said| said["heard"] == "agent_sign_in")
                .collect()
        };
        bench.ask(json!({
            "ask": "start_agent_sign_in", "device": device, "profile": profile,
            "harness": Harness::IN_MEH[0].slug(),
        }));
        assert_eq!(stages(&mut bench)[0]["stage"], "starting");
        bench
            .actor
            .finished(Done::AgentSignInBegan(profile, Some(Ok(Arc::new(7)))));
        bench.actor.told(news(open(0)));
        let said = stages(&mut bench);
        assert_eq!(said[0]["url"], "https://claude.ai/oauth");
        assert_eq!(said[0]["refused"], Value::Null);

        let sends = json!({"ask": "send_agent_sign_in_code", "code": "abc"});
        bench.ask(sends.clone());
        assert_eq!(stages(&mut bench)[0]["stage"], "checking");
        bench.actor.told(news(open(1)));
        let said = stages(&mut bench);
        let refused = "Claude refused that code. Open the page again to get a new one.";
        assert_eq!(said[0]["refused"], refused);

        bench.actor.told(news(AgentSignInIs::Done { profile }));
        let said = stages(&mut bench);
        assert_eq!(said[0]["stage"], "done");
        assert_eq!(said[0]["profile"], json!(profile));
        bench.ask(sends);
        assert_eq!(stages(&mut bench), [Value::Null; 0], "it's over");
    }

    #[test]
    fn asking_twice_to_sign_in_to_chatgpt_opens_one_page() {
        let mut bench = bench();
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(bench.actor.runtime.clone());
        bench.actor.board.connects(link);
        for id in [1, 2] {
            let door = bench.actor.runtime.block_on(Door::open()).expect("a door");
            bench
                .actor
                .finished(Done::DoorOpened(Some(id), None, Ok(door)));
        }
        let is_going = |bench: &Bench| bench.actor.board.is_doing(|_: &StartChatGptSignIn| true);
        while is_going(&bench) {
            bench.happens();
        }
        let next = || {
            let said = meh_testing::next_from(&bench.heard);
            serde_json::from_str::<Value>(&said).expect("JSON")
        };
        let mut replies = vec![];
        while replies.len() < 2 {
            let said = next();
            if said["heard"] == "reply" {
                replies.push((said["ok"].clone(), said["error"].clone()));
            }
        }
        assert_eq!(replies[0], replies[1], "neither ends the other");
    }

    #[test]
    fn a_page_you_closed_opens_again_and_goes_with_its_gateway() {
        let mut bench = bench();
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(bench.actor.runtime.clone());
        let index = bench.actor.runtime.block_on(link.index());
        let index = Box::new(index.expect("an index"));
        let mut all = meh_client::sign_ins::wanted(&index);
        let to = all.find(|to| matches!(to, SignInTo::Connector { .. }));
        let to = sign_ins::id(to.expect("a connector"));
        drop(all);
        bench.actor.board.connects(link.clone());
        bench.actor.told(Told::News(News::All { index }));
        let pages = |bench: &Bench| -> Vec<Value> {
            let heard = bench.heard().into_iter();
            let pages = heard.filter(|said| said["heard"] == "sign_in_page");
            pages.map(|said| said["url"].clone()).collect()
        };
        bench.ask(json!({"ask": "sign_in", "to": to}));
        let first = loop {
            bench.happens();
            if let [page] = &pages(&bench)[..] {
                break page.clone();
            }
        };
        assert!(first.is_string());
        bench.ask(json!({"ask": "sign_in", "to": to}));
        assert_eq!(pages(&bench), [first], "the same page is back");
        bench.actor.board.connects(link);
        bench.actor.settle();
        assert_eq!(pages(&bench), [Value::Null]);
        assert!(bench.actor.in_browser.is_none());
    }

    #[test]
    fn mock_mode_connects_in_memory_and_forgets_without_touching_disk() {
        let mut bench = bench();
        bench.ask(json!({"ask": "mock", "scenario": "typical", "instant": true}));
        let told = bench.actor.runtime.block_on(async {
            let news = bench.actor.news.as_mut().expect("mock news stream");
            meh_testing::soon(news.news.recv())
                .await
                .expect("initial news")
        });
        bench.actor.told(told);
        assert!(bench.actor.standing == Standing::Online);
        assert!(bench.actor.board.index.threads.len() >= 6);
        bench.ask(json!({"ask": "draft", "key": "new", "text": "unsaved mock draft"}));
        assert_eq!(
            bench.on_disk("new"),
            None,
            "mock mode never writes drafts to disk"
        );
        let older = older_drafts::file(&bench.home);
        std::fs::write(&older, b"{}").expect("a file");
        bench.actor.told(Told::Refused("it was removed".into()));
        assert!(older.exists(), "a demo leaves what's yours alone");
        bench.ask(json!({"ask": "forget"}));
        assert!(bench.actor.mock.is_none());
        assert!(bench.actor.standing == Standing::Unpaired);
    }

    #[test]
    fn a_file_picked_before_the_words_were_replaced_never_gets_in() {
        let mut bench = bench();
        let picks = |bench: &mut Bench, set: u64| {
            let path = bench.home.join("picked.txt");
            std::fs::write(&path, b"private").expect("a file");
            bench.ask(json!({
                "ask": "attach", "key": "new", "name": "picked.txt", "path": path, "set": set
            }));
            path
        };
        bench.actor.tell_drafts();
        let set = bench.actor.drafts_set;
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Private"}));
        bench.actor.told(Told::Refused("it was removed".into()));
        let heard = bench.heard();
        let drafts = heard.iter().rfind(|said| said["heard"] == "drafts");
        let drafts = drafts.expect("the app hears that they're gone");
        assert_eq!(drafts["drafts"], json!({}));
        assert_eq!(drafts["set"], json!(set + 1));
        let path = picks(&mut bench, set);
        assert!(!path.exists());
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Private", "set": set}));
        assert!(bench.actor.board.drafts().of(&Of::New).is_none());
    }

    #[test]
    fn what_an_older_app_kept_is_asked_for_again_if_it_cant_be_read() {
        let home = meh_testing::Folder::new();
        let file = older_drafts::file(&home);
        std::fs::create_dir(&file).expect("it can't be read");
        let mut stores = stores_in(&home).expect("the rest opens");
        assert!(stores.drafts.couldnt_save().is_some());
        drop(stores);
        std::fs::remove_dir(&file).expect("it was there");
        std::fs::write(&file, r#"{"typed":{"new":"Kept"}}"#).expect("a file");
        let stores = stores_in(&home).expect("the stores");
        assert_eq!(stores.drafts.text(&Of::New), "Kept");
        assert!(!file.exists());
    }

    mod panel;

    fn sources(folder: &Path, kind: &str) -> Vec<String> {
        let entries = std::fs::read_dir(folder).expect("a folder").flatten();
        let read = |path: std::path::PathBuf| match path.is_dir() {
            true => sources(&path, kind),
            false if path.extension().is_some_and(|its| its == kind) => {
                vec![std::fs::read_to_string(path).expect("a source")]
            }
            false => vec![],
        };
        entries.flat_map(|entry| read(entry.path())).collect()
    }

    fn asked_in(source: &str) -> BTreeSet<String> {
        let starts = ["\"ask\":", "\"ask\" to", "ask("];
        let after = starts.iter().flat_map(|start| source.split(start).skip(1));
        let name = |after: &str| {
            let (name, _) = after.trim_start().strip_prefix('"')?.split_once('"')?;
            Some(name.to_owned())
        };
        after
            .filter_map(name)
            .filter(|name| name != "ask")
            .collect()
    }

    #[test]
    fn both_apps_only_ask_what_there_is() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (folder, kind) in [("ios/Meh", "swift"), ("android/app/src/main", "kt")] {
            let sources = sources(&root.join(folder), kind);
            let asked: BTreeSet<_> = sources.iter().flat_map(|its| asked_in(its)).collect();
            assert!(asked.len() > 40, "{folder} asks {asked:?}");
            for name in asked {
                let read = serde_json::from_value::<Ask>(json!({"ask": name}));
                let why = read.err().map(|error| error.to_string());
                let is_known = why.is_none_or(|why| !why.contains("unknown variant"));
                assert!(is_known, "{folder} asks for {name}, which nothing answers");
            }
        }
    }
}
