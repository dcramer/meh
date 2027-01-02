mod artifact;
mod connection;
mod conversation;
mod html;
mod media;
mod panel;
mod project_icons;
mod screens;
mod search;

use crate::{
    commands::{Ask, Asked, PageOf, WhileLocked},
    device_model::name_to_pair_with,
    downloads::Savings,
    drafts::Writing,
    keys::{self, Keys},
    lifecycle::You,
    load::ShownLoad,
    lock::{self, Lock, Moment},
    models::{self, Models},
    new_thread::Starting,
    notification_reply::{FromOutside, Outside},
    notifications::Notifications,
    paired,
    panel::{
        Panel,
        artifact_view::ArtifactView,
        expanded_item::{Large, ShownId},
        html_page::HtmlView,
    },
    permissions::PermissionSheet,
    profiles,
    screens::{
        Eye, Screens, Which, locked,
        viewport::{Does as OnGlass, Glass, Wants as FromGlass},
    },
    services::{Doing, ServicePage, Services, scope_of},
    session_state::{self, Last},
    settings::{self, Prefs},
    sign_ins::{self, Goes, ISNT_OPEN, SignIns},
    skills,
    spaces::SpaceForm,
    speech::{Speech, YourWords},
    sync_status::{RefreshedBy, SyncStatus},
    temp_files::AllHanded,
    toasts::{PhoneToasts, ToastAction},
    todos,
    usage::Usage,
    view,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use jiff::tz::TimeZone;
use media::Attachments;
use meh_client::{
    access_revoked::{AccessRevoked, AccessRevokedStore},
    actions::{Act, Ended},
    client_state::{ClientState, Happened, Notice, Problem, Stores},
    compose, connectors,
    conversation::{Around, Came, Conversation, Own, View, Waiting},
    device_alerts::how_to_resume,
    domain_proxy::{DomainProxy, Gates},
    drafts::{self, Brings, Of},
    empty_states::{Moment as EmptyState, say},
    file_download::Went,
    files::{Linked, Opened},
    formatting::sentence,
    html_page::RequestRef,
    link::{Following, Link, Network, Told},
    now_ms,
    oauth_callback::OAuthCallbackServer,
    pasted_env::{self, PastedEnv},
    sidebar,
    skills::Offers,
    speech::Vocabulary,
    tabs::Key,
    theme::{Theme, ThemePalette},
    thread_cache::ThreadCache,
    toasts::{Kind as ToastKind, Words as ToastWords},
    views::SharedDid,
    webview_inbound::{self, BlockRef},
    webview_outbound::{ConversationView, Host, Platform},
};
use meh_client_mock::Mock;
use meh_link::{
    api::{
        InTurn, Said, Scope, ScreenRef, Whose,
        agents::InstallAgent,
        automations::DismissAutomationFindings,
        connectors::{SignOut, TryConnector},
        extensions::PinPage,
        notifications::SayHere,
        profiles::{
            AddProfile, GetAccounts, GroupProfile, RemoveProfile, RenameProfile, SetProfileEnv,
        },
        provider_keys::{FinishProviderSignIn, ProviderSignInStarted, StartProviderSignIn},
        settings::{Change, SetHeardAs, SetWord},
        sign_ins::SignInTo,
        threads::{AdoptThread, SuggestTitle, ThreadsFound},
        updates::{CheckAgent, UpdateAgent},
        views::Clicked,
    },
    client::{ClientError, Paired},
    habitat::HabitatKind,
    keys::DeviceKey,
    reporting,
    search::Results,
    shared::ToolOwner,
};
use meh_phone_api::{self as api, GatewayStatus, PhoneEvent, ServiceAction};
use meh_proto::{
    formatting,
    id::{DeviceId, ProfileId, ThreadId},
};
use project_icons::ProjectIcons;
use search::{PendingJump, ThreadSearch};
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
    fence: Arc<Mutex<DomainProxy>>,
    glass: Arc<Mutex<Glass>>,
    speech: Speech,
    _network: Network,
}

const LEFT: &str = "This device was unpaired from its gateway";
pub(super) const DOESNT_MANAGE: &str = "This device doesn't have permission for that.";
const ON_YOUR_COMPUTER: &str = "Open that in meh on your computer";
const ISNT_PAIRED: &str = "This phone isn't paired with a gateway yet";
const ISNT_THERE: &str = "That's no longer open";

enum Done {
    Paired(u64, Result<Box<(Paired, DeviceKey)>, String>, Option<u64>),
    Forgot(Option<u64>),
    UsedScreen(
        Which,
        InTurn,
        Option<meh_screens::view::Side>,
        Result<Option<Said>, ClientError>,
    ),
    FoundTitles(u64, Result<ThreadsFound, ClientError>),
    FoundMessages(u64, Result<Results, ClientError>),
    DoorOpened(
        Option<u64>,
        Option<ProfileId>,
        Result<OAuthCallbackServer, String>,
    ),
    AgentSignInBegan(ProfileId, Option<Ended<u64>>),
    ProviderCallbackServerOpened(u64, StartProviderSignIn, Option<OAuthCallbackServer>),
    ProviderSignInBegan(u64, String, Option<Ended<ProviderSignInStarted>>),
    ProviderCameBack(u64, String),
    ProviderFinished(u64, Option<Ended<()>>),
    CodeSent(ProfileId, Option<u64>, Option<Ended<()>>),
    Opened(u64, u64, ThreadId, Result<Opened, (String, String)>),
    Clicked(Option<ThreadId>, Option<Ended<Clicked>>),
    HtmlActionEnded(RequestRef, ThreadId, SharedDid, Option<Ended<Clicked>>),
    HtmlDetailsRead(RequestRef, Result<Value, String>),
    PictureFailed(ThreadId, String),
    KeptBlock(u64, Result<PathBuf, (String, String)>),
    Copied(u64, Result<Value, (String, String)>),
    SignInChecked(u64, Result<Option<String>, ClientError>),
    Went(u64, Went),
    Attached(Option<u64>, Of, u64, Result<drafts::Arrived, String>),
    ProjectIcon(u64, String, Option<Vec<u8>>),
    ArtifactRead(
        u64,
        DeviceId,
        meh_proto::id::ArtifactId,
        Result<meh_link::api::artifacts::ReadArtifactReply, ClientError>,
    ),
    ArtifactEvent(
        u64,
        DeviceId,
        meh_proto::id::ArtifactId,
        meh_link::api::artifacts::ArtifactEvent,
    ),
    ArtifactMutation(
        DeviceId,
        meh_proto::id::ArtifactId,
        String,
        Result<meh_proto::artifact::StateMutationOutcome, ClientError>,
    ),
    ArtifactRestored(
        u64,
        meh_proto::id::ArtifactId,
        Option<Ended<meh_proto::artifact::ArtifactSummary>>,
    ),
    ArtifactVersionsLoaded(
        u64,
        meh_proto::id::ArtifactId,
        Result<meh_link::api::artifacts::ListArtifactVersionsReply, ClientError>,
    ),
    ArtifactPreviewLoaded(
        u64,
        DeviceId,
        meh_proto::id::ArtifactId,
        u64,
        Result<meh_link::api::artifacts::ReadArtifactReply, ClientError>,
    ),
    PermissionRead(
        u64,
        u64,
        Result<meh_link::api::permissions::PermissionQuestion, String>,
    ),
    PermissionApproved(
        u64,
        Result<meh_link::api::permissions::ApprovalAnswer, String>,
    ),
    ConnectorKeySaved(u64, u64, Result<(), String>),
    ArtifactInspectEvent(
        u64,
        meh_proto::id::ArtifactId,
        meh_link::api::artifacts::ArtifactInspectEvent,
    ),
    ArtifactEvalClaimed(
        u64,
        meh_proto::id::ArtifactId,
        u64,
        String,
        Option<String>,
        Result<meh_link::api::artifacts::ClaimArtifactEvalReply, ClientError>,
    ),
    ArtifactEvalTimedOut(u64, meh_proto::id::ArtifactId, String),
    SpaceCreated {
        id: Option<u64>,
        form_id: u64,
        generation: u64,
        promoting: Option<meh_client::spaces::Promoting>,
        ended: Option<Ended<meh_link::api::SpaceSummary>>,
    },
    RingsSynced(u64, meh_link::api::notifications::SayWhatRings, bool),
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
        let _ = std::fs::remove_file(home.join("folded.json"));
        let stores = paired::stores_in(&home)?;
        let glass = Arc::<Mutex<Glass>>::default();
        let screens = Screens::seen_through(glass.clone());
        let runtime = network.handle();
        let (actor, outcomes) = Actor::new(home, (ear.clone(), eye), runtime, stores, screens);
        let words = actor.words.clone();
        let speech = Speech::start(&actor.home, ear.clone(), &network.handle(), words);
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
                    .and_then(|it| it["request_id"].as_u64());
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
    copies: ThreadCache,
    gates: Gates,
) -> (Conversation<ToApp>, UnboundedReceiver<Came>) {
    let (mut page, came) = page(ToApp { ear, of: None }, copies, gates);
    page.set_inset(ABOVE_THE_COMPOSER, false);
    (page, came)
}

fn page(
    to: ToApp,
    copies: ThreadCache,
    gates: Gates,
) -> (Conversation<ToApp>, UnboundedReceiver<Came>) {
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

pub(crate) fn own_may(board: &ClientState, scope: Scope) -> bool {
    let phone = meh_link::pairing::DeviceKind::Phone;
    let own = board.link.as_ref().map(|link| link.paired().device);
    own.map_or_else(
        || phone.default_may(scope),
        |own| meh_client::devices::may(&board.index, own, phone, scope),
    )
}

fn waits(waiting: Waiting, is_shown: bool) -> &'static str {
    match waiting {
        Waiting::Loading if !is_shown => "loading",
        Waiting::Offline if !is_shown => "offline",
        Waiting::No | Waiting::Loading | Waiting::Offline => "no",
        Waiting::Gone => "gone",
        Waiting::Crashed => "crashed",
    }
}

fn around(look: ThemePalette) -> Around {
    Around {
        look,
        pace: 1.,
        workers_here: BTreeSet::new(),
    }
}

struct Actor {
    words: YourWords,
    fence: Arc<Mutex<DomainProxy>>,
    lock: Lock,
    you: You,
    told_new: Option<Value>,
    large: Option<Large<ToApp>>,
    attachments: Attachments,
    home: PathBuf,
    mock: Option<Mock>,
    ear: Ear,
    eye: Eye,
    screens: Screens,
    lacks: Vec<Option<String>>,
    runtime: Handle,
    board: ClientState,
    starting: Starting,
    space_form: SpaceForm,
    permission_sheet: PermissionSheet,
    models: Models,
    search: ThreadSearch,
    pending_jump: Option<PendingJump>,
    usage: Usage,
    load: ShownLoad,
    keys: Keys,
    service: ServicePage,
    panel: Panel,
    html: HtmlView,
    artifact: ArtifactView,
    arriving: BTreeMap<Of, usize>,
    draft_generations: BTreeMap<Of, u64>,
    offers: Offers,
    standing: Standing,
    shut_out: AccessRevokedStore,
    pairing_attempt: u64,
    last_heard_ms: Option<u64>,
    writing: Writing,
    told_outbox: usize,
    told_updating: bool,
    has_synced: bool,
    sync: SyncStatus,
    news: Option<Following<Told>>,
    page: Conversation<ToApp>,
    waiting: Option<(ThreadId, &'static str)>,
    can_dismiss: bool,
    copies: ThreadCache,
    done: UnboundedSender<Done>,
    outside: Outside,
    dirty: bool,
    greeting: &'static str,
    notifications: Notifications,
    prefs: Prefs,
    look: ThemePalette,
    other_threads_open: bool,
    folded_groups: BTreeSet<sidebar::Group>,
    expanded_artifacts: BTreeSet<ThreadId>,
    collapsed_artifacts: BTreeSet<ThreadId>,
    expanded_all_artifacts: BTreeSet<ThreadId>,
    open_thread_artifacts: Option<ThreadId>,
    project_icons: ProjectIcons,
    sign_ins: SignIns,
    savings: Savings,
    toasts: PhoneToasts,
    gateway_generation: u64,
    operation_generation: u64,
    open_seq: u64,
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

fn answer_to(id: Option<u64>, answer: Result<Value, String>) -> Value {
    match answer {
        Ok(value) => json!({"heard": "reply", "id": id, "ok": value}),
        Err(error) => json!({"heard": "reply", "id": id, "error": error}),
    }
}

impl Actor {
    fn new(
        home: PathBuf,
        (ear, eye): (Ear, Eye),
        runtime: Handle,
        stores: Stores,
        screens: Screens,
    ) -> (Self, Outcomes) {
        let copies = ThreadCache::ahead(&stores.local, EARLY);
        let (board, happened) = ClientState::new(stores);
        let fence = DomainProxy::raise();
        let you = You::were_in(Last::load(session_state::file(&home)));
        let (mut page, came) = conversation(ear.clone(), copies.clone(), fence.gates());
        page.set_conversation_view(you.last().conversation_view());
        let html = ear.clone();
        let (done, finished) = unbounded_channel();
        let prefs = Prefs::load(settings::prefs_file(&home));
        let finishes_quietly = prefs.finishes_quietly();
        let actor = Self {
            words: YourWords::default(),
            fence: Arc::new(Mutex::new(fence)),
            lock: Lock::load(lock::file(&home)),
            you,
            told_new: None,
            large: None,
            attachments: Attachments::default(),
            savings: Savings::new(&home),
            toasts: PhoneToasts::default(),
            gateway_generation: 0,
            operation_generation: 0,
            open_seq: 0,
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
            space_form: SpaceForm::default(),
            permission_sheet: PermissionSheet::default(),
            models: Models::default(),
            search: ThreadSearch::default(),
            pending_jump: None,
            usage: Usage::default(),
            load: ShownLoad::default(),
            keys: Keys::default(),
            service: ServicePage::default(),
            panel: Panel::default(),
            html: HtmlView::new(ToApp {
                ear: html.clone(),
                of: Some(PageOf::Html),
            }),
            artifact: ArtifactView::new(ToApp {
                ear: html,
                of: Some(PageOf::Artifact),
            }),
            arriving: BTreeMap::new(),
            draft_generations: BTreeMap::new(),
            offers: Offers::default(),
            standing: Standing::Unpaired,
            shut_out: AccessRevokedStore::open(&home),
            pairing_attempt: 0,
            last_heard_ms: None,
            writing: Writing::default(),
            told_outbox: 0,
            told_updating: false,
            has_synced: false,
            sync: SyncStatus::default(),
            news: None,
            page,
            waiting: None,
            can_dismiss: false,
            copies,
            done,
            outside: Outside::default(),
            dirty: false,
            greeting: say(EmptyState::NewThread, now_ms()),
            notifications: Notifications::with_finishes_quietly(finishes_quietly),
            prefs,
            look: ThemePalette::of(Theme::System, true),
            other_threads_open: false,
            folded_groups: BTreeSet::new(),
            expanded_artifacts: BTreeSet::new(),
            collapsed_artifacts: BTreeSet::new(),
            expanded_all_artifacts: BTreeSet::new(),
            open_thread_artifacts: None,
            project_icons: ProjectIcons::default(),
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

    fn reply(&mut self, id: Option<u64>, answer: Result<Value, String>) {
        let Some(id) = id else {
            if let Err(error) = answer
                && self.board.link.is_some()
                && !self.shut_out.is_shut_out()
            {
                self.toast_words(ToastKind::Failed, ToastWords::of(&error));
            }
            return;
        };
        self.tell(answer_to(Some(id), answer));
    }

    fn own(&self) -> Option<DeviceId> {
        self.board.link.as_ref().map(|link| link.paired().device)
    }

    fn own_may(&self, scope: Scope) -> bool {
        own_may(&self.board, scope)
    }

    fn manages(&self) -> bool {
        self.own_may(Scope::Manage)
    }

    fn can_operate(&self) -> bool {
        self.own_may(Scope::Operate)
    }

    fn tell_standing(&mut self) {
        self.told_outbox = self.board.waiting();
        self.told_updating = self.is_gateway_updating();
        let standing = match &self.standing {
            Standing::Unpaired => api::Standing::Unpaired,
            Standing::Connecting => api::Standing::Connecting,
            Standing::Online => api::Standing::Online,
            Standing::Offline(why) => api::Standing::Offline {
                trouble: self.board.why_away(),
                why: (!self.told_updating).then(|| sentence(why)),
                is_updating: self.told_updating,
            },
            Standing::Suspended => api::Standing::Suspended {
                why: how_to_resume(&self.board.gateway_name()),
            },
            Standing::Removed(why) => api::Standing::Removed { why: why.clone() },
            Standing::TooOld => api::Standing::TooOld {
                trouble: "meh is too old".to_owned(),
                why: "This app is too old for your gateway. Update it.".to_owned(),
            },
        };
        let link = self.board.link.as_ref();
        let paired = link.map(Link::paired);
        let status = GatewayStatus {
            standing,
            access_revoked: self.shut_out.get().map(|revoked| match revoked {
                AccessRevoked::Blocked => api::AccessRevoked::Blocked,
                AccessRevoked::Removed => api::AccessRevoked::Removed,
            }),
            gateway: paired.map(|paired| paired.gateway_name.clone()),
            gateway_key: paired.map(|paired| paired.gateway_key.to_string()),
            address: link.and_then(Link::address),
            last_heard_ms: self.last_heard_ms,
            outbox_waiting: self.told_outbox as u32,
            you: self.own().map(|own| own.to_string()),
        };
        self.tell(json!(PhoneEvent::Standing(status)));
    }

    fn is_gateway_updating(&self) -> bool {
        matches!(self.standing, Standing::Offline(_)) && self.board.is_gateway_updating()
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
            if was_disconnected != self.is_disconnected() && self.search.is_active() {
                self.tell_found();
            }
        }
    }

    fn wakes(&mut self) {
        if let Some(link) = &self.board.link {
            link.look_again();
            if self.news.is_none() {
                self.news = Some(link.follow());
                self.sync.set_list_outdated(true);
                self.page.resubscribe();
            }
        }
    }

    fn happened(&mut self, happened: Happened) {
        for notice in self.board.happened(happened) {
            match notice {
                Notice::Problem(Problem { what, why, .. }) => self.toast_failed(&what, &why),
                Notice::Answered(answer) => self.answered(&answer),
                Notice::NotAnswered(answer, problem) => self.not_answered(&answer, &problem),
                Notice::NotSent(thread, _)
                    if self.page.thread() == Some(thread) && !self.you.is_covered() => {}
                Notice::NotSent(_, Problem { what, why, .. }) => self.toast_failed(&what, &why),
                Notice::SettingsAreBack => {}
                Notice::SpacesChanged => {
                    self.follow_diagnostics();
                    self.bring_project_icons();
                }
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
            let sync_changes = after(self.sync.next_change_in(Instant::now()));
            let update_ends_in = self.board.update_ends_in().unwrap_or_default();
            let update_ends = after(self.told_updating.then_some(update_ends_in));
            let toast_expires = after(self.toasts.next_in(Instant::now()));
            let can_refresh = self.is_looked_at() && self.has_synced && !self.is_disconnected();
            let file_refreshes = after(
                can_refresh
                    .then(|| {
                        self.large
                            .as_ref()
                            .and_then(|large| large.refreshes_in(Instant::now()))
                    })
                    .flatten(),
            );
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
                () = sync_changes => {}
                () = update_ends => {}
                () = toast_expires => {}
                () = file_refreshes => {}
            }
            self.settle();
        }
    }

    fn settle(&mut self) {
        self.settle_toasts_at(Instant::now());
        self.send_held_once_settled();
        self.settle_sync_at(Instant::now());
        if self.told_updating != self.is_gateway_updating() {
            self.tell_standing();
        }
        if let Some(said) = self.sign_ins.follows_the_browser(&self.board) {
            self.dirty = true;
            self.tell(said);
        }
        self.board
            .has_open(self.page.thread().into_iter().collect());
        self.says_where_you_are();
        if self.standing != Standing::Online && !self.shut_out.is_shut_out() {
            self.dirty |= self.shows_unread().is_some();
        }
        self.dirty |= self.board.has_changed() || self.board.waiting() != self.told_outbox;
        self.follow_screens();
        let lacks = self.what_screens_lack();
        if self.lacks != lacks {
            self.lacks = lacks;
            self.tell_screens();
        }
        self.panel.follows(&self.board, self.is_looked_at());
        let can_refresh = self.is_looked_at() && self.has_synced && !self.is_disconnected();
        if let Some(large) = &mut self.large {
            large.follow_thread(&self.board, can_refresh, Instant::now());
        }
        self.sync_html();
        self.push_artifact_subscriptions();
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

    fn showing(&self) -> sidebar::Showing {
        sidebar::Showing {
            open: self.page.thread(),
            open_artifact: self.artifact.active().map(|(_, id)| id),
            other_expanded: self.other_threads_open,
            folded_groups: self.folded_groups.clone(),
            expanded_artifacts: self.expanded_artifacts.clone(),
            collapsed_artifacts: self.collapsed_artifacts.clone(),
            expanded_all_artifacts: self.expanded_all_artifacts.clone(),
            unsent: self.board.not_sent(),
        }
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
            Vocabulary::of(&self.board.index.state);
        if self.board.waiting() != self.told_outbox {
            self.tell_standing();
        }
        let Some(own) = self.own() else { return };
        self.leaves_a_hidden_space();
        self.sees_panel();
        self.read_open();
        self.board.has_changed();
        let is_looked_at = self.is_looked_at();
        self.notifications
            .follow(&self.board, is_looked_at, now_ms());
        let showing = self.showing();
        let disconnected = self.is_disconnected();
        self.greeting = say(EmptyState::NewThread, now_ms());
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
                notify_finished: self.notifications.notify_finished(),
                last: self.you.last(),
            },
        );
        self.tell(json!(PhoneEvent::View(Box::new(view))));
        self.tell_thread_artifacts();
        let starting = self.starting.news(&self.board.index);
        let space_form = self.space_form.news(&self.board.index, self.can_operate());
        let models = self.models.news(&self.board);
        self.tell_each(starting.into_iter().chain(space_form).chain(models));
        self.sync_permission_sheet();
        let usage = self.usage.news(&self.board.index, is_looked_at, now_ms());
        let load = self.load.news(&self.board, is_looked_at, now_ms());
        let key = self.keys.news(&self.board, is_looked_at, now_ms());
        let service = self.service_news(is_looked_at);
        self.tell_each([usage, load, key, service].into_iter().flatten());
        self.tell_panel();
        if self.artifact.sync_glances(&self.board) {
            self.tell_artifact();
        }
        self.page.set_up(&self.board, around(self.look));
        self.page
            .set_conversation_view(self.you.last().conversation_view());
        self.page.shows(&self.board);
        if let Some(large) = &mut self.large {
            large.page.set_up(&self.board, around(self.look));
        }
        self.finds_your_place();
    }

    fn tell_thread_artifacts(&mut self) {
        let Some(thread) = self.open_thread_artifacts else {
            return;
        };
        let Some(sheet) =
            crate::sidebar::thread_artifacts_sheet(&self.board, thread, self.can_operate())
        else {
            self.open_thread_artifacts = None;
            self.tell(json!({"heard": "thread_artifacts_closed"}));
            return;
        };
        self.tell(serde_json::to_value(meh_phone_api::PhoneEvent::ThreadArtifacts(sheet)).unwrap());
    }

    fn read_open(&mut self) {
        let thread = match self.standing {
            Standing::Online => self.you.reads(self.page.thread(), self.is_looked_at()),
            _ => self.shows_unread(),
        };
        if let Some(thread) = thread {
            self.board.read(thread);
        }
    }

    fn shows_unread(&self) -> Option<ThreadId> {
        let thread = self.you.reads(self.page.thread(), self.is_looked_at())?;
        let unread = self.board.index.threads.get(&thread)?.summary.unread?;
        (self.page.shown_seq()? >= unread).then_some(thread)
    }

    fn a_minute_passes(&mut self) {
        self.say_its_used();
        let has_ages =
            self.board.index.threads.values().any(|listed| {
                listed.summary.archived.is_none() && listed.summary.last_active_ms > 0
            });
        self.dirty |= self.greeting != say(EmptyState::NewThread, now_ms())
            || self.board.as_of().is_some()
            || self.panel.overview.of().is_some()
            || !self.board.index.automations.is_empty()
            || !self.board.index.automation_findings.is_empty()
            || has_ages;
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
        self.service.looks_again();
        self.dirty = true;
    }

    fn finished(&mut self, done: Done) {
        match done {
            Done::UsedScreen(which, in_turn, about, answer) => {
                self.used_screen(which, in_turn, about, answer);
            }
            Done::Attached(id, of, generation, kept) => {
                self.attached(id, of, generation, kept);
            }
            Done::Paired(attempt, result, id) => self.paired(attempt, result, id),
            Done::FoundTitles(generation, answer) => self.found_titles(generation, answer),
            Done::FoundMessages(generation, answer) => self.found_messages(generation, answer),
            Done::AgentSignInBegan(profile, began) => {
                let said = self.sign_ins.began(&mut self.board, profile, began);
                self.tell_each(said);
            }
            Done::ProviderSignInBegan(attempt, provider, began) => {
                let said = self
                    .sign_ins
                    .provider_began(&mut self.board, attempt, provider, began);
                self.tell_each(said);
                let done = self.done.clone();
                let hears = move |run, back| {
                    let _ = done.send(Done::ProviderCameBack(run, back));
                };
                let runtime = &self.runtime;
                self.sign_ins.waits_for_callback(runtime, hears);
            }
            Done::ProviderCallbackServerOpened(attempt, asked, server) => {
                let provider = asked.provider.clone();
                if let Some(asked) = self.sign_ins.with_redirect(attempt, asked, server) {
                    self.does_then(asked, move |began| {
                        Done::ProviderSignInBegan(attempt, provider, began)
                    });
                }
            }
            Done::ProviderCameBack(run, back) => {
                let finishes = self.sign_ins.provider_came_back(run, back);
                self.finish_provider_sign_in(finishes);
            }
            Done::ProviderFinished(run, ended) => match ended {
                Some(Ok(_)) => self.sign_ins.has_finished_provider(run),
                Some(Err(why)) => {
                    let is_online = self.standing == Standing::Online;
                    let (board, sign_ins) = (&mut self.board, &mut self.sign_ins);
                    let said = sign_ins.couldnt_finish_provider(board, run, &why, is_online);
                    self.tell_each(said);
                }
                None => {}
            },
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
            Done::Opened(generation, open_seq, thread, _)
                if generation != self.operation_generation
                    || open_seq != self.open_seq
                    || self.shut_out.is_shut_out()
                    || self.page.thread() != Some(thread) => {}
            Done::Opened(_, _, thread, Ok(opened)) => self.opened(thread, opened),
            Done::Opened(_, _, _, Err((what, why))) => self.toast_failed(&what, &why),
            Done::Clicked(thread, ended) => self.clicked(thread, ended),
            Done::HtmlActionEnded(request, thread, told, ended) => {
                let is_told = self.html.finish_action(request, &told, ended.as_ref());
                self.clicked(Some(thread), ended.filter(|its| !is_told || its.is_ok()));
            }
            Done::HtmlDetailsRead(request, details) => {
                self.html.settle(request, details);
            }
            Done::PictureFailed(thread, path) => self.panel.picture_failed(thread, path),
            Done::ProjectIcon(generation, sum, png) => {
                self.finished_project_icon(generation, sum, png)
            }
            Done::ArtifactRead(generation, gateway, artifact, reply) => {
                self.finish_artifact_read(generation, gateway, artifact, reply);
            }
            Done::ArtifactEvent(generation, gateway, artifact, event) => {
                self.finish_artifact_event(generation, gateway, artifact, event);
            }
            Done::ArtifactMutation(gateway, artifact, op_id, outcome) => {
                self.finish_artifact_mutation(gateway, artifact, op_id, outcome);
            }
            Done::ArtifactRestored(generation, artifact, ended) => {
                self.finish_artifact_restored(generation, artifact, ended);
            }
            Done::ArtifactVersionsLoaded(generation, artifact, res) => {
                self.finish_artifact_versions(generation, artifact, res);
            }
            Done::ArtifactPreviewLoaded(generation, gateway, artifact, version, res) => {
                self.finish_artifact_preview(generation, gateway, artifact, version, res);
            }
            Done::ArtifactInspectEvent(generation, artifact, event) => {
                self.finish_artifact_inspect_event(generation, artifact, event);
            }
            Done::ArtifactEvalClaimed(generation, artifact, version, eval_id, agent_name, res) => {
                self.finish_artifact_eval_claimed(
                    generation, artifact, version, eval_id, agent_name, res,
                );
            }
            Done::ArtifactEvalTimedOut(generation, artifact, eval_id) => {
                self.finish_artifact_eval_timeout(generation, artifact, eval_id);
            }
            Done::SpaceCreated {
                id,
                form_id,
                generation,
                promoting,
                ended,
            } => self.space_created(id, form_id, generation, promoting, ended),
            Done::RingsSynced(generation, rings, ok) => {
                self.notifications.rings_synced(generation, rings, ok);
            }
            Done::Waited => self.dirty = true,
            Done::KeptBlock(generation, _) if generation != self.gateway_generation => {}
            Done::KeptBlock(_, Ok(path)) => {
                self.savings.is_ready(&path);
                self.hand_over_saved();
            }
            Done::KeptBlock(_, Err((what, why))) => self.toast_failed(&what, &why),
            Done::Copied(generation, _)
                if generation != self.operation_generation || self.shut_out.is_shut_out() => {}
            Done::Copied(_, Ok(said)) => self.tell(said),
            Done::Copied(_, Err((what, why))) => self.toast_failed(&what, &why),
            Done::SignInChecked(generation, _)
                if generation != self.operation_generation || self.shut_out.is_shut_out() => {}
            Done::SignInChecked(_, Ok(Some(why))) => self.toast_cant(&why),
            Done::SignInChecked(_, Ok(None)) => {}
            Done::SignInChecked(_, Err(error)) => {
                self.toast_failed("Couldn't check sign-in", &paired::words(&error));
            }
            Done::Went(saving, went) => {
                if let Some((name, error)) = self.savings.went(saving, went) {
                    let why = self.board.why(&error);
                    self.toast_failed(&format!("Couldn't save {name}"), &why);
                }
                self.tell(self.savings.said());
                self.hand_over_saved();
            }
            Done::Forgot(id) => self.forgot(id),
            Done::PermissionRead(session_id, load_id, result) => {
                self.permission_sheet.loaded(session_id, load_id, result);
                self.tell_permission_sheet();
            }
            Done::PermissionApproved(session_id, result) => {
                if let Some(why) = self
                    .permission_sheet
                    .approved(&self.board, session_id, result)
                {
                    self.toast_failed("Couldn't approve request", &why);
                }
                self.sync_permission_sheet();
            }
            Done::ConnectorKeySaved(generation, ..) if generation != self.gateway_generation => {}
            Done::ConnectorKeySaved(_, session_id, result) => {
                if let Some(why) = self.permission_sheet.key_saved(session_id, result) {
                    self.toast_failed("Couldn't save key", &why);
                }
                self.tell_permission_sheet();
            }
        }
    }

    #[expect(clippy::disallowed_methods, reason = "it tries again by itself")]
    pub(super) fn sync_rings(&mut self) {
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let Some((generation, rings)) = self.notifications.next_rings_sync() else {
            return;
        };
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let mut ok = false;
            for attempt in 0..3 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_secs(attempt)).await;
                }
                if link.tell(rings).await.is_ok() {
                    ok = true;
                    break;
                }
            }
            let _ = done.send(Done::RingsSynced(generation, rings, ok));
        });
    }

    fn sign_in(&mut self, to: SignInTo) {
        if !self.has_synced {
            self.sign_ins.waits_for_the_list(to);
            return;
        }
        if !self.manages() {
            return self.toast_cant(DOESNT_MANAGE);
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
        &mut self,
        profile: ProfileId,
        device: Option<DeviceId>,
        habitat: Option<HabitatKind>,
    ) {
        if !self.manages() {
            return self.toast_cant(DOESNT_MANAGE);
        }
        let Some(looks) = sign_ins::looks_where_its_set_up(&self.board, profile, device) else {
            let index = &self.board.index;
            return self.tell(sign_ins::on_the_sheet(index, profile, device, habitat));
        };
        let (done, generation) = (self.done.clone(), self.operation_generation);
        self.runtime.spawn(async move {
            let _ = done.send(Done::SignInChecked(generation, looks.await));
        });
    }

    fn starts_chatgpt_sign_in(
        &mut self,
        id: Option<u64>,
        profile: Option<ProfileId>,
        door: OAuthCallbackServer,
    ) {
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

    fn asking<T, F>(&mut self, id: Option<u64>, asks: impl FnOnce(Link) -> F)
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
            let answer = asked.await.map(|value| json!(value));
            let answer = answer.map_err(|error| paired::words(&error));
            if id.is_some() {
                ear(answer_to(id, answer).to_string());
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

    fn finish_provider_sign_in(&mut self, finishes: Option<FinishProviderSignIn>) {
        let Some(finishes) = finishes else { return };
        let run = finishes.run;
        self.does_then(finishes, move |ended| Done::ProviderFinished(run, ended));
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
                let chosen = chosen.map_err(|error| format!("Couldn't save: {error}"));
                return self.reply(id, chosen.map(|()| Value::Null));
            }
            Ask::Mock { scenario, instant } => return self.enter_mock(id, &scenario, instant),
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
                self.look = ThemePalette::of(theme, dark);
                self.artifact.set_look(&self.look);
                self.dirty = true;
            }
            Ask::OtherThreads { open } => {
                self.other_threads_open = open;
                self.dirty = true;
            }
            Ask::FoldedSections { sections } => {
                self.folded_groups = sections
                    .iter()
                    .filter_map(|id| sidebar::Group::from_id(id))
                    .collect();
                self.dirty = true;
            }
            Ask::SetConversationView { view } => {
                self.you
                    .set_shows_transcript(view == ConversationView::Transcript);
                self.page.set_conversation_view(view);
                self.dirty = true;
            }
            Ask::ToggleThreadArtifacts { thread } => {
                let mut showing = self.showing();
                let is_space = self
                    .board
                    .index
                    .threads
                    .get(&thread)
                    .is_some_and(|l| l.target.space().is_some());
                let is_active = showing.is_thread_artifacts_active(&self.board.index, thread);
                showing.toggle_artifacts_expanded(thread, is_space, is_active);
                self.expanded_artifacts = showing.expanded_artifacts;
                self.collapsed_artifacts = showing.collapsed_artifacts;
                self.expanded_all_artifacts = showing.expanded_all_artifacts;
                self.dirty = true;
            }
            Ask::ToggleThreadArtifactsAll { thread } => {
                if !self.expanded_all_artifacts.remove(&thread) {
                    self.expanded_all_artifacts.insert(thread);
                }
                self.dirty = true;
            }
            Ask::OpenThreadArtifacts { thread } => {
                self.open_thread_artifacts = Some(thread);
                self.tell_thread_artifacts();
            }
            Ask::CloseThreadArtifacts => {
                self.open_thread_artifacts = None;
            }
            Ask::ToastAction { id } => {
                let active = self.toasts_active();
                let (action, said) = self.toasts.take_action(id, Instant::now(), active);
                if let Some(said) = said {
                    self.tell(said);
                }
                if let Some(action) = action {
                    self.run_toast_action(action);
                }
            }
            Ask::PageSaid {
                said,
                of,
                attaching_new,
                attaching_thread,
            } => {
                return match of {
                    Some(PageOf::Thing(thing)) => self.panels_page_said(thing, said),
                    Some(PageOf::Html) => self.handle_html_message(&said, attaching_new),
                    Some(PageOf::Artifact) => {
                        self.handle_artifact_message(&said, attaching_new, attaching_thread);
                        self.reply(id, Ok(Value::Null));
                    }
                    None => self.page_said(said),
                };
            }
            Ask::PageCrashed { of } => match of {
                None => self.page.crashed(),
                Some(PageOf::Html) => {
                    self.html.crashed();
                    self.dirty = true;
                }
                Some(PageOf::Artifact) => {
                    self.artifact.crashed();
                    self.tell_artifact();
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
                    let had_origin = self.board.drafts().artifact_origin(&of).is_some();
                    if let Of::Thread(thread) = of
                        && is_new
                    {
                        self.you.is_written_in(thread);
                    }
                    let needed = of == Of::New && self.board.drafts().needs_project();
                    self.board.types(&of, &text);
                    if had_origin && self.board.drafts().artifact_origin(&of).is_none() {
                        self.tell(crate::drafts::artifact_origin(&self.board, &of, false));
                    }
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
                    None => self.reply(id, Err("This thread no longer exists".into())),
                };
            }
            Ask::Detach { key, file } => {
                if let Some(of) = Of::keyed(&key) {
                    self.board.detaches(&of, file);
                    self.tell(crate::drafts::attached(&self.board, &of));
                }
            }
            Ask::ClearReply { key } => {
                if let Some(of) = Of::keyed(&key) {
                    self.board.set_reply_to(&of, None);
                    self.tell(crate::drafts::reply_to(&self.board, &of));
                }
            }
            Ask::ClearArtifactOrigin { key } => {
                if let Some(of) = Of::keyed(&key) {
                    self.board.set_artifact_origin(&of, None);
                    self.tell(crate::drafts::artifact_origin(&self.board, &of, false));
                }
            }
            Ask::InFront => {
                if self.you.comes_to_front(now_ms()) {
                    self.news = None;
                }
                self.wakes();
                self.lock.is_back(Moment::now());
                self.tell_lock();
                self.looks_again();
                self.say_its_used();
                if self.artifact.is_open_and_visible() {
                    self.artifact.resume();
                }
                self.drain_artifact_mutations();
            }
            Ask::InBack => {
                self.board.flush_drafts();
                let (index, open) = (&self.board.index, self.page.thread());
                self.you
                    .goes_to_back(index, open, self.mock.is_none(), now_ms());
                self.lock.leaves(Moment::now());
                self.screens.looks_away();
                self.artifact.pause();
            }
            Ask::MayNotify { on } => {
                self.notifications.may_ring(on);
                self.sync_rings();
                self.dirty = true;
            }
            Ask::NotifyFinished { on } => {
                let quietly = !on;
                if let Err(error) = self.prefs.set_finishes_quietly(quietly) {
                    return self.reply(id, Err(format!("Couldn't save: {error}")));
                }
                self.notifications.finishes_quietly(quietly);
                self.sync_rings();
                self.dirty = true;
            }
            Ask::RegisterPush { push } => self.notifications.registers(&self.board, push),
            Ask::FallsAsleep => {
                if self.you.falls_asleep() {
                    self.news = None;
                    self.board.stop_listening();
                    self.board.local().flush();
                }
            }
            Ask::Refresh => return self.refresh(id.map(RefreshedBy::Request)),
            Ask::LookAgain => {
                self.wakes();
                self.board.send_what_waits();
                self.drain_artifact_mutations();
            }
            Ask::Zone { name, is_24_hour } => {
                formatting::use_24_hour(is_24_hour);
                self.dirty = true;
                match TimeZone::get(&name) {
                    Ok(zone) => formatting::use_zone(zone),
                    Err(error) => return self.reply(id, Err(error.to_string())),
                }
            }
            Ask::Covered { on } => {
                self.you.covers(on);
                self.dirty = true;
            }
            Ask::ToastsVisible { on, frozen } => {
                let active = self.toasts_active();
                if let Some(said) = self.toasts.set_visible(on, frozen, Instant::now(), active) {
                    self.tell(said);
                }
            }
            Ask::Toast { kind, what, more } => {
                let words = match more {
                    Some(more) => ToastWords {
                        what: what.trim_end_matches('.').to_owned(),
                        more: Some(sentence(&more)),
                    },
                    None => ToastWords::of(&what),
                };
                self.toast_words(kind, words);
            }
            Ask::CloseToast { toast } => self.close_toast(toast),
            Ask::Chose { thread } => {
                self.pending_jump
                    .take_if(|jump| Some(jump.thread) != thread);
                self.you.chooses(thread, now_ms());
                self.dirty = true;
            }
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
                self.open_seq += 1;
                self.you.opens(thread, self.page.thread(), now_ms());
                self.page
                    .set_conversation_view(self.you.last().conversation_view());
                self.page.open(&self.board, thread, None);
                if let Some(jump) = self.pending_jump.take() {
                    self.page.find(jump.thread, jump.seq, jump.words);
                }
                self.waiting = None;
                self.dirty = true;
            }
            Ask::Close => {
                self.open_seq += 1;
                self.you.closes(self.page.thread(), now_ms());
                self.page.close();
                self.pending_jump = None;
                self.dirty = true;
            }
            Ask::OpenLink { url } => self.open_link(&url),
            Ask::OpenPrompt {
                text,
                source,
                attaching_new,
            } => self.open_prompt_from_view(text, source, attaching_new),
            Ask::CopyMessage => self.page.copy_message(),
            Ask::ReplyToMessage { of } => match of {
                None => self.page.reply_to_message(),
                Some(PageOf::Thing(thing)) => {
                    if let Some(large) = self.large.as_mut().filter(|large| large.is(&thing)) {
                        large.page.reply_to_message();
                    }
                }
                Some(PageOf::Html | PageOf::Artifact) => {}
            },
            Ask::JumpTo { thread, seq, words } => {
                self.jump_to(PendingJump { thread, seq, words });
            }
            Ask::JumpToReply { thread } => self.jump_to_reply(thread),
            Ask::FindWords { thread, words } => {
                if self.page.thread() == Some(thread) {
                    self.page.find_words(words.as_deref());
                }
            }
            Ask::FindStep { thread, older } => {
                if self.page.thread() == Some(thread) {
                    self.page.find_step(older);
                }
            }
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
            Ask::Pick {
                thread: Some(thread),
                pick,
            } => self.picks_in(thread, pick),
            Ask::Pick { thread: None, pick } => {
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
                    Some(thread) => {
                        let start = self.board.space_start(thread);
                        models::find(index, thread, start, &list, &typed)
                    }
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
            Ask::Served { path, of, range } => {
                return self.serves(id, of, &path, range.as_deref());
            }
            Ask::Frame {
                path,
                of,
                is_doc_nav,
            } => return self.frame(id, of, &path, is_doc_nav),
            Ask::OpenArtifact { thread, artifact } => self.open_artifact(thread, artifact),
            Ask::CloseArtifact => self.close_artifact(),
            Ask::ArtifactVisible { on } => self.artifact_visible(on),
            Ask::ArtifactResolveConflict { retry_mine } => {
                self.resolve_artifact_conflict(retry_mine)
            }
            Ask::ArtifactReload => self.reload_artifact(),
            Ask::ArtifactStopEval => self.stop_artifact_eval(),
            Ask::ArtifactResumeEval => self.resume_artifact_eval(),
            Ask::ArtifactSnapshot {
                eval_id,
                png_base64,
                error,
            } => self.finish_artifact_snapshot(eval_id, png_base64, error),
            Ask::ArtifactRestoreVersion {
                version,
                expected_version,
                with_state_rev,
            } => self.restore_artifact_version(version, expected_version, with_state_rev),
            Ask::ArtifactListVersions => self.list_artifact_versions(),
            Ask::ArtifactPreviewVersion { version } => self.preview_artifact_version(version),
            Ask::ArtifactReadSource => self.read_artifact_source(),
            Ask::ArtifactExportHtml { include_state } => self.export_artifact_html(include_state),
            Ask::ArtifactCompose {
                thread,
                artifact,
                name,
                text,
                attaching_new,
                attaching_thread,
            } => {
                let action = match text {
                    Some(text) => {
                        meh_client::artifact_compose::ArtifactComposeAction::Send { text }
                    }
                    None => meh_client::artifact_compose::ArtifactComposeAction::Ask,
                };
                let _ = self.compose_from_artifact(
                    thread,
                    artifact,
                    name,
                    action,
                    None,
                    attaching_new,
                    attaching_thread,
                );
            }
            Ask::SendArtifactMessage {
                thread,
                artifact,
                name,
                text,
                from_prompt,
            } => return self.send_artifact_message(id, thread, artifact, name, text, from_prompt),
            Ask::Jump { typed } => self.search(&typed),
            Ask::Skills {
                thread,
                project,
                text,
                cursor,
            } => {
                let mention_context = thread
                    .map(meh_client::artifact_mentions::MentionContext::Thread)
                    .or_else(|| {
                        project.map(|p| {
                            meh_client::artifact_mentions::MentionContext::Target(
                                self.board.index.state.resolve_target(p),
                            )
                        })
                    });
                let new = |project| {
                    let index = &self.board.index;
                    let target = index.state.resolve_target(project);
                    self.starting.in_target(index, target).whose_skills(target)
                };
                let thread = thread.map(|thread| Whose::Thread { thread });
                let of = thread.or_else(|| project.and_then(new));
                let menu = skills::read(
                    &mut self.offers,
                    &self.board,
                    of,
                    mention_context,
                    &text,
                    cursor,
                );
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
            Ask::SetSkill {
                source,
                skill_id,
                on,
                sum,
            } => {
                if !self.manages() {
                    return self.reply(id, Err(DOESNT_MANAGE.into()));
                }
                let set_skills = match settings::set_skill_request(
                    &self.board.index,
                    &source,
                    &skill_id,
                    on,
                    sum.as_deref(),
                ) {
                    Ok(set_skills) => set_skills,
                    Err(why) => return self.reply(id, Err(why)),
                };
                return self.acts(id, set_skills, |_| Value::Null);
            }
            Ask::Usage { by, on } => {
                self.usage.is_shown(&self.board, by, on);
                self.dirty = true;
            }
            Ask::DeviceLoad { device } => {
                self.load.looks_at(&self.board, device);
                self.dirty = true;
            }
            Ask::TurnScope { device, scope, on } => {
                self.board
                    .change(meh_link::api::members::TurnScope { device, scope, on });
            }
            Ask::SettleQuestion { device, question } => {
                self.board.change(meh_link::api::members::SettleQuestion {
                    device,
                    question,
                    since_ms: None,
                });
            }
            Ask::SuspendDevice { device } => {
                self.board
                    .change(meh_link::api::members::SuspendDevice { device });
            }
            Ask::ResumeDevice { device } => {
                self.board.change(meh_link::api::members::ResumeDevice {
                    device,
                    since_ms: None,
                });
            }
            Ask::RemoveDevice { device } => {
                if self.own() == Some(device) {
                    return self.forgets(id);
                }
                self.board
                    .change(meh_link::api::members::RemoveDevice { device });
            }
            Ask::RenameDevice { device, name } => {
                let name = name.trim().to_owned();
                if !name.is_empty() {
                    self.board.change(Change::Name {
                        of: meh_link::api::settings::Named::Device(device),
                        name,
                    });
                }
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
            Ask::ActOnService { owner, act } => return self.act_on_service(owner, act),
            Ask::LookAtService { owner } => {
                self.service.looks_at(owner);
                self.dirty = true;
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
            Ask::DismissAutomationFindings { runs, automation } => {
                return self.acts(id, DismissAutomationFindings { runs, automation }, |_| {
                    Value::Null
                });
            }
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
            Ask::SuggestTitle { thread, current } => {
                #[expect(clippy::disallowed_methods, reason = "the field shows that it waits")]
                return self.asking(id, |link| link.tell(SuggestTitle { thread, current }));
            }
            Ask::GroupProfile { profile, group } => {
                self.board.change(GroupProfile { profile, group })
            }
            Ask::SetProfileEnv {
                profile,
                name,
                value,
            } => {
                return self.change_words(
                    id,
                    SetProfileEnv {
                        profile,
                        name,
                        value,
                    },
                );
            }
            Ask::PasteProfileEnv { profile, text } => {
                let state = &self.board.index.state;
                let pasted = pasted_env::read(state, profile, &text, now_ms());
                let said = match pasted.filter(|_| self.manages()) {
                    Some(PastedEnv::One { name, value }) if !text.ends_with('=') => {
                        json!({"variable": {"name": name, "value": value}})
                    }
                    Some(PastedEnv::Several { changes, refused }) => {
                        for change in changes {
                            self.board.change(change);
                        }
                        json!({"added": {"refused": refused}})
                    }
                    _ => json!({}),
                };
                return self.reply(id, Ok(said));
            }
            Ask::RemoveProfile { profile } => self.board.change(RemoveProfile { profile }),
            Ask::PinPage {
                extension,
                page,
                pinned,
            } => self.board.change(PinPage {
                extension,
                page,
                pinned,
            }),
            Ask::MoveInSidebar { thread, direction } => {
                let item = sidebar::item_of(&self.board.index, thread);
                let moved = self.board.move_by_one(&self.showing(), item, direction);
                if let Some(moved) = moved {
                    self.board.move_in_sidebar(moved);
                }
            }
            Ask::DropInSidebar {
                thread,
                section,
                before,
            } => {
                let item_of = |thread| sidebar::item_of(&self.board.index, thread);
                let (item, before) = (item_of(thread), before.map(item_of));
                let over = sidebar::Group::from_id(&section);
                let drop = over.and_then(|over| {
                    let showing = self.showing();
                    self.board.drop_on(&showing, item, over, before)
                });
                if let Some(sidebar::SidebarDrop::Move(moved)) = drop {
                    self.board.move_in_sidebar(moved);
                }
                self.dirty = true;
            }
            Ask::DropOnSpace { thread, space } => self.move_to_space(thread, space),
            Ask::ChangeArtifact { artifact, command } => {
                self.run_artifact_command(artifact, command);
            }
            Ask::GetAccounts { device } => {
                let device_name = compose::name(&self.board.index, device);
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
            Ask::StartProviderSignIn(to) => {
                let asked = match to.asks() {
                    Ok(asked) => asked,
                    Err(why) => return self.reply(id, Err(why)),
                };
                let (attempt, said) = self.sign_ins.starts_provider(&asked);
                self.tell(said);
                let done = self.done.clone();
                self.runtime.spawn(async move {
                    let server = OAuthCallbackServer::open().await.ok();
                    let _ = done.send(Done::ProviderCallbackServerOpened(attempt, asked, server));
                });
            }
            Ask::FinishProviderSignIn { back } => {
                let finishes = self.sign_ins.finishes_provider(back);
                let finishes = finishes.ok_or_else(|| ISNT_OPEN.to_owned());
                return self.acts_unless(id, finishes, |()| Value::Null);
            }
            Ask::EndProviderSignIn => self.sign_ins.ends_provider(&mut self.board),
            Ask::StartChatGptSignIn { profile } => {
                let done = self.done.clone();
                self.runtime.spawn(async move {
                    let door = OAuthCallbackServer::open()
                        .await
                        .map_err(|error| error.to_string());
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
                if self.artifact.sync_glances(&self.board) {
                    self.tell_artifact();
                }
            }
            Ask::LookAway => {
                let before = self.panel.project();
                self.panel.looks_away();
                let dismissed = self.html.dismiss_native_confirmation();
                self.tell_each(dismissed);
                self.dirty |= self.panel.project() != before;
            }
            Ask::List(now) => {
                if self.panel.overview.of() != Some(now.thread) {
                    self.draws_once_its_slow();
                }
                self.panel.overview.lists(now);
                self.dirty = true;
            }
            Ask::ListAway => self.panel.overview.leaves(),
            Ask::OpenThing(opens) => self.open_thing(opens),
            Ask::CloseThing => self.large = None,
            Ask::OpenPage { thread, url } => {
                self.open_link(&url);
                self.sees(thread, &Key::Page(url));
            }
            Ask::OpenFile { thread, path } => {
                self.opens_listed_file(Linked { thread, path });
            }
            Ask::Click(click) => return self.clicks(id, click),
            Ask::AnswerHtmlConfirmation { number, yes } => {
                self.answer_html_confirmation(number, yes);
            }
            Ask::AnswerArtifactConfirmation { number, yes } => {
                self.answer_artifact_confirmation(number, yes);
            }
            Ask::Picture { thread, path } => return self.picture(id, Linked { thread, path }),
            Ask::SaveFile { thread, path } => {
                let started = self.saves(Linked { thread, path });
                if id.is_none() {
                    if let Err(why) = started {
                        self.toast_cant(&why);
                    }
                    return;
                }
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
                    if id.is_none() {
                        if let Err(why) = started {
                            self.toast_cant(&why);
                        }
                        return;
                    }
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
                screen,
                takes_video,
            } => self.watch_screen(watching, thread, screen, takes_video),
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
            Ask::OpenSpaceForm { promote } => {
                if !self.can_operate() {
                    return self.reply(
                        id,
                        Err("Creating spaces isn't allowed for this device.".into()),
                    );
                }
                let opened = match promote {
                    Some(thread) => {
                        self.space_form
                            .open_promote(&self.board.index, thread, now_ms())
                    }
                    None => self.space_form.open_create(&self.board.index, now_ms()),
                };
                if let Err(why) = opened {
                    return self.reply(id, Err(why));
                }
                self.tell_space_form();
            }
            Ask::UpdateSpaceForm(change) => {
                self.space_form.update(&self.board.index, change);
                self.tell_space_form();
            }
            Ask::CloseSpaceForm => {
                self.space_form.close();
                self.tell_space_form();
            }
            Ask::ClosePermissionSheet => {
                self.permission_sheet.close();
                self.tell_permission_sheet();
            }
            Ask::TogglePermissionSkill { id: skill_id } => {
                self.permission_sheet.toggle_skill(&skill_id);
                self.tell_permission_sheet();
            }
            Ask::ApprovePermissionSheet => {
                if let Some((session_id, approve)) =
                    self.permission_sheet.begin_approve(&self.board)
                {
                    self.tell_permission_sheet();
                    let Some(link) = self.board.link.clone() else {
                        let _ = self.permission_sheet.approved(
                            &self.board,
                            session_id,
                            Err("Not connected to your gateway.".into()),
                        );
                        self.tell_permission_sheet();
                        return;
                    };
                    let done = self.done.clone();
                    #[expect(clippy::disallowed_methods, reason = "the sheet shows that it waits")]
                    self.runtime.spawn(async move {
                        let result = link
                            .tell(approve)
                            .await
                            .map_err(|error| paired::words(&error));
                        let _ = done.send(Done::PermissionApproved(session_id, result));
                    });
                } else {
                    self.tell_permission_sheet();
                }
            }
            Ask::DeclinePermissionSheet => {
                if let Some(permission) = self.permission_sheet.decline_target() {
                    let _ = self.board.decline_permission(permission);
                }
                self.permission_sheet.close();
                self.tell_permission_sheet();
            }
            Ask::RetryPermissionSheet => {
                if let Some((session_id, load_id, permission)) = self.permission_sheet.begin_retry()
                {
                    self.tell_permission_sheet();
                    self.load_permission(session_id, load_id, permission);
                }
            }
            Ask::SubmitConnectorKey { header, secret } => {
                match self
                    .permission_sheet
                    .begin_save_key(&self.board, header, secret)
                {
                    Ok((session_id, asked)) => {
                        self.tell_permission_sheet();
                        let Some(link) = self.board.link.clone() else {
                            let _ = self.permission_sheet.key_saved(
                                session_id,
                                Err("Not connected to your gateway.".into()),
                            );
                            self.tell_permission_sheet();
                            return;
                        };
                        let (done, generation) = (self.done.clone(), self.gateway_generation);
                        #[expect(
                            clippy::disallowed_methods,
                            reason = "the sheet shows that it waits"
                        )]
                        self.runtime.spawn(async move {
                            let result = link
                                .tell(asked)
                                .await
                                .map_err(|error| paired::words(&error));
                            let _ =
                                done.send(Done::ConnectorKeySaved(generation, session_id, result));
                        });
                    }
                    Err(why) => {
                        self.permission_sheet.set_connect_trouble(why);
                        self.tell_permission_sheet();
                    }
                }
            }
            Ask::StartConnectSignIn => {
                if !self.manages() {
                    self.permission_sheet
                        .set_connect_trouble(meh_client::permissions::SIGN_IN_ELSEWHERE.into());
                    self.tell_permission_sheet();
                    return;
                }
                if let Some(owner) = self.permission_sheet.connect_sign_in_owner() {
                    self.permission_sheet.close();
                    self.tell_permission_sheet();
                    let page = self.sign_ins.opens_its_page(&mut self.board, owner);
                    self.tell_each(page);
                    self.dirty = true;
                }
            }
            Ask::ReadRequestedSkill {
                permission,
                id: skill_id,
                name,
                sum,
            } => {
                return self.asking(id, |link| {
                    let asked = link.ask(meh_link::api::permissions::ReadRequestedSkill {
                        permission,
                        id: skill_id,
                        sum,
                    });
                    async move {
                        Ok(crate::permissions::requested_skill_review(
                            &name,
                            &asked.await?,
                        ))
                    }
                });
            }
            Ask::CreateSpace => {
                let can_operate = self.can_operate();
                match self.space_form.begin_submit(&self.board.index, can_operate) {
                    Ok((form_id, creates, promoting)) => {
                        self.tell_space_form();
                        let generation = self.gateway_generation;
                        self.does_then(creates, move |ended| Done::SpaceCreated {
                            id,
                            form_id,
                            generation,
                            promoting,
                            ended,
                        });
                        return;
                    }
                    Err((shown_inline, why)) => {
                        self.tell_space_form();
                        if id.is_some() || !shown_inline {
                            self.reply(id, Err(why));
                        }
                        return;
                    }
                }
            }
        }
        self.reply(id, Ok(Value::Null));
    }

    fn act_on_service(&mut self, owner: ToolOwner, act: ServiceAction) {
        let Some(row) = connectors::row_of(&self.board.index, owner) else {
            return self.toast_cant(ISNT_THERE);
        };
        if !self.own_may(scope_of(&act)) {
            return self.toast_cant(DOESNT_MANAGE);
        }
        let offers = self.with_services(|_, its| its.offers(&row));
        if !offers.has(&act) {
            return self.toast_cant("This action isn't available right now.");
        }
        match act {
            ServiceAction::SignIn | ServiceAction::SwitchAccount => {
                self.board
                    .stops(|its: &TryConnector| its.connector == owner);
                let page = self.sign_ins.opens_its_page(&mut self.board, owner);
                self.tell_each(page);
            }
            ServiceAction::SignOut => {
                self.board
                    .stops(|its: &TryConnector| its.connector == owner);
                drop(self.board.does(SignOut { connector: owner }));
            }
            ServiceAction::Check => {
                self.service.looks_again();
                drop(self.board.does(TryConnector { connector: owner }));
            }
            ServiceAction::AddKey | ServiceAction::SetKey { .. } => {
                match self.permission_sheet.open_key(&self.board, owner, act) {
                    Ok(_) => self.tell_permission_sheet(),
                    Err(why) => self.toast_cant(&why),
                }
            }
        }
        self.dirty = true;
    }

    fn with_services<T>(&self, asks: impl FnOnce(&ClientState, &Services) -> T) -> T {
        let may = |scope| self.own_may(scope);
        let doing = |owner| Doing::of(&self.board, owner);
        let its = Services {
            in_browser: self.sign_ins.in_browser(),
            may: &may,
            doing: &doing,
            stale: self.board.as_of().is_some() || !self.board.is_up_to_date(),
        };
        asks(&self.board, &its)
    }

    fn service_news(&mut self, is_looked_at: bool) -> Option<Value> {
        let mut service = std::mem::take(&mut self.service);
        let said = self.with_services(|board, its| service.news(board, its, is_looked_at));
        self.service = service;
        said
    }

    fn tell_space_form(&mut self) {
        let said = self.space_form.news(&self.board.index, self.can_operate());
        self.tell_each(said);
    }

    pub(super) fn open_permission_review(
        &mut self,
        thread: ThreadId,
        permission: meh_proto::id::PermissionId,
    ) {
        match self
            .permission_sheet
            .open_review(&self.board, thread, permission)
        {
            Ok((session_id, load_id)) => {
                self.tell_permission_sheet();
                self.load_permission(session_id, load_id, permission);
            }
            Err(why) => self.toast_cant(&why),
        }
    }

    pub(super) fn open_connect_key(
        &mut self,
        thread: ThreadId,
        owner: meh_link::shared::ToolOwner,
    ) {
        match self.permission_sheet.open_connect(
            &self.board,
            thread,
            owner,
            meh_client::permissions::AwaitedSignInKind::Key,
        ) {
            Ok(_) => self.tell_permission_sheet(),
            Err(why) => self.toast_cant(&why),
        }
    }

    fn load_permission(
        &mut self,
        session_id: u64,
        load_id: u64,
        permission: meh_proto::id::PermissionId,
    ) {
        let Some(link) = self.board.link.clone() else {
            self.permission_sheet.loaded(
                session_id,
                load_id,
                Err("Not connected to your gateway.".into()),
            );
            self.tell_permission_sheet();
            return;
        };
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let result = link
                .ask(meh_link::api::permissions::GetPermission { permission })
                .await
                .map_err(|error| paired::words(&error));
            let _ = done.send(Done::PermissionRead(session_id, load_id, result));
        });
    }

    fn sync_permission_sheet(&mut self) {
        let online = !self.is_disconnected();
        let reload = self.permission_sheet.sync(&self.board, online);
        self.tell_permission_sheet();
        if let Some((session_id, load_id, permission)) = reload {
            self.load_permission(session_id, load_id, permission);
        }
    }

    fn tell_permission_sheet(&mut self) {
        let said = self.permission_sheet.news(&self.board, |owner| {
            self.board
                .is_doing(|its: &meh_client::actions::SignsIn| its.connector == owner)
                .then(|| "Finish in your browser".to_owned())
        });
        self.tell_each(said);
    }

    fn space_created(
        &mut self,
        id: Option<u64>,
        form_id: u64,
        generation: u64,
        promoting: Option<meh_client::spaces::Promoting>,
        ended: Option<Ended<meh_link::api::SpaceSummary>>,
    ) {
        if generation != self.gateway_generation || self.shut_out.is_shut_out() {
            self.space_form.cancelled(form_id);
            return self.reply(id, Err(LEFT.to_owned()));
        }
        match ended {
            None => {
                self.space_form.cancelled(form_id);
                self.tell_space_form();
                self.reply(id, Err(LEFT.to_owned()));
            }
            Some(Ok(summary)) => {
                let was_open = self.space_form.close_if(form_id);
                self.tell_space_form();
                let of = Of::Thread(summary.thread_id);
                let seeded = if let Some(promoting) = promoting
                    && summary.group == promoting.group
                    && self.board.drafts().text(&of).is_empty()
                {
                    let title = self
                        .board
                        .index
                        .threads
                        .get(&promoting.thread)
                        .map_or(promoting.title.as_str(), |listed| {
                            listed.summary.title.as_str()
                        });
                    let can_adopt = if self.board.index.threads.contains_key(&promoting.thread) {
                        meh_client::spaces::can_adopt(&self.board.index.threads, promoting.thread)
                    } else {
                        promoting.can_adopt
                    };
                    let draft =
                        meh_client::spaces::promote_draft(promoting.thread, title, can_adopt);
                    self.board.types(&of, &draft);
                    Some(draft)
                } else {
                    None
                };
                if was_open {
                    if let Some(draft) = seeded {
                        self.tell_each(crate::drafts::replaced_focused(&self.board, &of, &draft));
                    }
                    self.go(summary.thread_id);
                } else if let Some(draft) = seeded {
                    self.tell_each(crate::drafts::replaced(&self.board, &of, &draft));
                }
                self.dirty = true;
                self.reply(id, Ok(json!({"thread": summary.thread_id})));
            }
            Some(Err(why)) => {
                let words = why.words();
                let shown_inline =
                    self.space_form
                        .failed(form_id, words.clone(), why.may_have_arrived, now_ms());
                self.tell_space_form();
                if id.is_some() || !shown_inline {
                    self.reply(id, Err(words));
                }
            }
        }
    }

    fn change_words<E>(&mut self, id: Option<u64>, asked: E)
    where
        E: meh_link::shared::setting::Setting + Into<meh_client::settings::Wanted>,
    {
        if !self.manages() {
            return self.reply(
                id,
                Err("This device doesn't have permission. Turn it on in Settings > Devices on another device.".into()),
            );
        }
        let mut state = self.board.index.state.clone();
        if let Err(error) = state.show(&asked, now_ms()) {
            return self.reply(id, Err(sentence(&error.to_string())));
        }
        self.board.change(asked);
        self.reply(id, Ok(Value::Null));
    }

    fn open_link(&mut self, url: &str) {
        if let Some(thread) = meh_client::read_link(url) {
            return self.go(thread);
        }
        if webview_inbound::opens_outside(url) {
            self.tell(json!({"heard": "open_link", "url": url}));
        }
    }

    fn go(&mut self, thread: ThreadId) {
        self.you.chooses(Some(thread), now_ms());
        self.tell(json!({"heard": "go", "thread": thread}));
    }

    fn toasts_active(&self) -> bool {
        self.is_looked_at() && !self.shut_out.is_shut_out()
    }

    fn settle_sync_at(&mut self, now: Instant) {
        let is_thread_outdated = self.page.is_shown() && self.page.waiting() == Waiting::Loading;
        let is_offline = self.is_disconnected();
        let is_catching_up = (self.sync.is_list_outdated() || is_thread_outdated) && !is_offline;
        for by in self.sync.take_finished_refreshes(is_catching_up, now) {
            match by {
                RefreshedBy::Request(id) => self.reply(Some(id), Ok(Value::Null)),
                RefreshedBy::ConversationPage => self.page.finish_refresh(),
            }
        }
        let is_visible = self.you.is_in_front() && !self.shut_out.is_shut_out();
        let shows_a_copy = is_visible && (self.has_synced || self.board.knows_a_list());
        let as_of = (is_offline && shows_a_copy).then(|| self.board.as_of());
        let note = self
            .sync
            .update_note(is_catching_up && shows_a_copy, as_of.flatten(), now);
        self.tell_each(note);
    }

    pub(super) fn refresh(&mut self, by: Option<RefreshedBy>) {
        self.news = None;
        self.wakes();
        self.board.send_what_waits();
        self.drain_artifact_mutations();
        if let Some(by) = by {
            self.sync.start_refresh(by, Instant::now());
        }
    }

    fn settle_toasts_at(&mut self, now: Instant) {
        let active = self.toasts_active();
        if let Some(said) = self.toasts.settle(now, active) {
            self.tell(said);
        }
    }

    fn move_to_space(&mut self, thread: ThreadId, space: ThreadId) {
        self.dirty = true;
        if !self.board.adopters(thread).contains(&space) {
            return;
        }
        self.send_held();
        let asked = AdoptThread {
            thread,
            parent: space,
            was: None,
        };
        if let Some(change) = self.board.hold(asked) {
            let name = &self.board.index.threads[&space].summary.title;
            self.toast_undoable(format!("Moved to {name}"), ToastAction::TakeBack(change));
        }
    }

    fn send_held(&mut self) {
        if let Some((toast, _)) = self.toasts.held_change() {
            self.close_toast(toast);
        }
        self.board.send_held();
    }

    fn send_held_once_settled(&mut self) {
        let held = self.toasts.held_change();
        let can_undo = held.is_some_and(|(_, change)| self.board.is_held(change));
        if !can_undo || !self.you.is_in_front() {
            self.send_held();
        }
    }

    fn close_toast(&mut self, toast: u64) {
        let active = self.toasts_active();
        if let Some(said) = self.toasts.close(toast, Instant::now(), active) {
            self.tell(said);
        }
    }

    fn clear_toasts(&mut self) {
        if let Some(said) = self.toasts.clear() {
            self.tell(said);
        }
    }

    fn toast_words(&mut self, kind: ToastKind, words: ToastWords) {
        if self.board.link.is_none() || self.shut_out.is_shut_out() {
            return;
        }
        let active = self.toasts_active();
        if let Some(said) = self.toasts.add(kind, words, Instant::now(), active) {
            self.tell(said);
        }
    }

    fn toast_failed(&mut self, what: &str, why: &str) {
        if self.board.link.is_none() || self.shut_out.is_shut_out() {
            return;
        }
        let active = self.toasts_active();
        if let Some(said) = self.toasts.failed(what, why, Instant::now(), active) {
            self.tell(said);
        }
    }

    fn toast_done(&mut self, words: &str) {
        self.toast_words(ToastKind::Done, ToastWords::of(words));
    }

    fn toast_cant(&mut self, words: &str) {
        if self.board.link.is_none() || self.shut_out.is_shut_out() {
            return;
        }
        let active = self.toasts_active();
        if let Some(said) = self.toasts.cant(words, Instant::now(), active) {
            self.tell(said);
        }
    }
}

#[cfg(test)]
mod tests;
