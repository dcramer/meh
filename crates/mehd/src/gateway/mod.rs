//! The gateway: who's allowed in, what's shared, and the way to every worker.
//!
//! Everything here is quick and in memory or SQLite, so it all sits behind one
//! lock that's never held while waiting for anything.

mod chatgpt;
mod connectors;
pub mod http;
mod sign_in;
mod store;

pub use store::{Audited, StoreError};

use crate::{
    now_ms,
    secrets::{Secrets, chatgpt_name, is_chatgpt, key_name, key_of, project_secrets, secret_name},
    worker::Worker,
};
use chatgpt::Session;
use meh_link::{
    api::{
        Ask, Challenge, ChatGptStarted, Commits, FinishChatGpt, Index, Lent, Listed, Moved,
        NewCode, News, Order, PairFinish, PairFinished, PairStart, PairStarted, Report, SignIn,
        StartChatGpt, StartThread, TerminalChunk, ThreadCommand, ThreadNews, Token, What, Why,
        WorkerCommand, WorkerInfo, family, proof_of_key,
    },
    keys::{DeviceKey, Purpose},
    pairing::{Attempt, Bytes, Code, DeviceKind, Introduction, Offer, PairError, Welcome},
    place,
    release::Version,
    shared::{Change, Op, Refused, Shared, Signed, State, Where},
    tls::GatewayCertificate,
};
use meh_proto::{
    event::{Archived, Event},
    id::{BlobId, ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Account,
    quota::Reading,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};
use store::Store;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

const TOKEN_LIFE: Duration = Duration::from_secs(10 * 60);
const CHALLENGE_LIFE: Duration = Duration::from_secs(60);
/// Workers report something at least every 15 seconds.
const WORKER_SILENCE: Duration = Duration::from_secs(45);
/// Cloning a big repository is the slowest thing a worker is asked to do.
const ORDER_LIMIT: Duration = Duration::from_secs(15 * 60);
const PAGE: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("sign in again")]
    SignedOut,
    #[error("this device isn't paired with the gateway, or was removed")]
    NotPaired,
    #[error("{0} is offline")]
    Offline(String),
    #[error("no such thread")]
    NoThread,
    #[error("{0} is becoming your gateway. Try again in a moment")]
    Moving(String),
    #[error("{} is your gateway now", .0.name)]
    Moved(Box<Moved>),
    #[error(transparent)]
    Pairing(#[from] PairError),
    #[error(transparent)]
    Refused(#[from] Refused),
    /// A worker said no, in its own words.
    #[error("{0}")]
    Worker(String),
    #[error(transparent)]
    ChatGpt(#[from] chatgpt::Error),
    #[error(transparent)]
    SignIn(#[from] sign_in::Error),
    #[error("the gateway couldn't save that: {0}")]
    Store(#[from] StoreError),
    #[error("the gateway's key or certificate: {0}")]
    Io(#[from] std::io::Error),
}

type Result<T> = std::result::Result<T, GatewayError>;

#[derive(Clone)]
pub struct Gateway(Arc<Inner>);

struct Inner {
    own: DeviceId,
    key: DeviceKey,
    /// Where it keeps everything.
    folder: PathBuf,
    name: String,
    certificate: GatewayCertificate,
    core: Mutex<Core>,
    /// The one in this program, which starts again when the gateway moves.
    worker: OnceLock<Worker>,
    openai: chatgpt::OpenAi,
    sign_ins: sign_in::SignIns,
    /// Held while a ChatGPT sign-in changes. Renewing one twice at once would end it.
    renewing: tokio::sync::Mutex<()>,
    /// With the one device it's for, if it isn't for all of them.
    news: broadcast::Sender<(Option<DeviceId>, News)>,
}

struct Core {
    shared: Shared,
    store: Store,
    index: Index,
    offer: Option<Offer>,
    attempts: HashMap<String, Attempt>,
    challenges: HashMap<Vec<u8>, Instant>,
    tokens: HashMap<String, (DeviceId, Instant)>,
    /// Open streams watch these. Dropping one ends that device's streams at once.
    sessions: HashMap<DeviceId, watch::Sender<()>>,
    links: HashMap<DeviceId, Link>,
    watches: HashMap<ThreadId, Watched>,
    terminals: HashMap<String, broadcast::Sender<TerminalChunk>>,
    used: HashMap<DeviceId, Instant>,
    /// Which computer each new thread was given, so that asking again after a lost
    /// reply doesn't give it another.
    placed: HashMap<ThreadId, DeviceId>,
    secrets: Secrets,
    /// Typed just now, for something the shared state doesn't have yet.
    new_secrets: BTreeMap<String, String>,
    /// Sign-ins to ChatGPT that are open in a browser, by whose it is.
    chatgpts: HashMap<DeviceId, chatgpt::Attempt>,
    signing_in: HashMap<(DeviceId, ConnectorId), sign_in::Attempt>,
    moving: Moving,
    next: u64,
}

/// Whether this is still the gateway.
enum Moving {
    No,
    /// It's taking over from this one, and not there for anyone else yet.
    From(DeviceId),
    /// Nothing may change until this computer has everything.
    To(String),
    Done(Box<Moved>),
}

struct Link {
    id: u64,
    orders: mpsc::UnboundedSender<Order>,
    pending: HashMap<u64, oneshot::Sender<std::result::Result<Value, String>>>,
    heard: Instant,
    lent: Option<Lent>,
}

struct Watched {
    apps: usize,
    wake: broadcast::Sender<Wake>,
}

#[derive(Clone)]
enum Wake {
    News(ThreadNews),
    /// The worker is back, so anything may have been missed.
    Back,
}

fn secret() -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

impl Core {
    fn next(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn device_name(&self, id: DeviceId) -> String {
        let device = self.shared.state().devices.get(&id);
        device.map_or_else(|| "that computer".to_owned(), |d| d.name.clone())
    }

    /// Send an order if the worker is there to get it. Never queued (GW5).
    fn send(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: What,
    ) -> Result<oneshot::Receiver<std::result::Result<Value, String>>> {
        let id = self.next();
        let offline = GatewayError::Offline(self.device_name(worker));
        let Some(link) = self.links.get_mut(&worker) else {
            return Err(offline);
        };
        link.orders
            .send(Order {
                id,
                device,
                traceparent: meh_telemetry::here(),
                what,
            })
            .map_err(|_| offline)?;
        let (reply, wait) = oneshot::channel();
        link.pending.insert(id, reply);
        Ok(wait)
    }

    /// Give each worker the keys of profiles that may run there (WR9, WR10) and the
    /// secrets of projects it can have, if that isn't what it was last given.
    fn lend(&mut self) {
        for worker in self.links.keys().copied().collect::<Vec<_>>() {
            let lent = self.has_a_use_for(worker);
            let link = self.links.get(&worker);
            if link.is_none_or(|link| link.lent.as_ref() == Some(&lent)) {
                continue;
            }
            let what = What::Lend { lent: lent.clone() };
            if self.send(worker, None, what).is_ok()
                && let Some(link) = self.links.get_mut(&worker)
            {
                link.lent = Some(lent);
            }
        }
    }

    fn has_a_use_for(&self, worker: DeviceId) -> Lent {
        let index = &self.index;
        let profiles = index.state.profiles.iter();
        let keys = profiles
            .filter(|(id, _)| place::allowed(index, worker, **id).is_ok())
            .filter_map(|(_, profile)| key_of(profile));
        let projects = index.state.projects.iter();
        let servers = projects
            .filter(|(id, _)| place::can_have(index, worker, **id).is_ok())
            .flat_map(|(id, project)| project_secrets(*id, project));
        let held = |name: String| {
            let mut kept = self.secret_to_lend(&name)?;
            if is_chatgpt(&name) {
                kept = Session::read(&kept)?.access()?.to_owned();
            }
            Some((name, kept))
        };
        let connectors = self.connectors_for(worker);
        let all = keys.chain(servers).chain(connectors);
        Lent(all.filter_map(held).collect())
    }
}

impl Gateway {
    /// Open the gateway's data in `dir`, making a new gateway the first time.
    pub fn open(dir: &Path, own: DeviceId, key: DeviceKey, name: &str) -> Result<Self> {
        Self::open_with(dir, own, key, name, chatgpt::OpenAi::address())
    }

    /// `openai` is where signing in with ChatGPT happens.
    pub fn open_with(
        dir: &Path,
        own: DeviceId,
        key: DeviceKey,
        name: &str,
        openai: String,
    ) -> Result<Self> {
        let store = Store::open(&dir.join("gateway.db"))?;
        let mut shared = Shared::load(own, store.changes()?)?;
        let certificate = GatewayCertificate::load_or_create(dir)?;
        if !shared.state().devices.contains_key(&own) {
            let (name, kind) = (name.to_owned(), DeviceKind::Computer);
            let device = Introduction {
                id: own,
                key: key.public(),
                name,
                kind,
            };
            let signed = shared.sign(Op::Device { device }, &key, now_ms());
            if let Some(slot) = shared.accept(&signed, now_ms())? {
                store.put_change(&slot, &signed)?;
            }
        }
        let mut workers = store.workers()?;
        workers.values_mut().for_each(|info| info.online = false);
        let index = Index {
            state: shared.state().clone(),
            newest: shared.newest(),
            threads: store.threads()?,
            workers,
            quotas: store.quotas()?,
            sign_ins: BTreeMap::new(),
        };
        let core = Core {
            shared,
            store,
            index,
            offer: None,
            attempts: HashMap::new(),
            challenges: HashMap::new(),
            tokens: HashMap::new(),
            sessions: HashMap::new(),
            links: HashMap::new(),
            watches: HashMap::new(),
            terminals: HashMap::new(),
            used: HashMap::new(),
            placed: HashMap::new(),
            secrets: Secrets::open(&dir.join("secrets.json"))?,
            new_secrets: BTreeMap::new(),
            chatgpts: HashMap::new(),
            signing_in: HashMap::new(),
            moving: Moving::No,
            next: 0,
        };
        let (news, _) = broadcast::channel(1024);
        let name = name.to_owned();
        Ok(Self(Arc::new(Inner {
            own,
            key,
            folder: dir.to_owned(),
            name,
            certificate,
            core: Mutex::new(core),
            worker: OnceLock::new(),
            openai: chatgpt::OpenAi::new(openai),
            sign_ins: sign_in::SignIns::default(),
            renewing: Default::default(),
            news,
        })))
    }

    fn core(&self) -> MutexGuard<'_, Core> {
        self.0.core.lock().unwrap()
    }

    pub fn id(&self) -> DeviceId {
        self.0.own
    }

    pub fn certificate(&self) -> &GatewayCertificate {
        &self.0.certificate
    }

    // Making another computer the gateway. `moving.rs` says how it goes.

    pub fn key(&self) -> &DeviceKey {
        &self.0.key
    }

    pub fn folder(&self) -> &Path {
        &self.0.folder
    }

    /// Whether `to` can be the gateway, as far as this one knows. Answers with what the
    /// two are called.
    pub fn may_move(&self, device: DeviceId, to: DeviceId) -> Result<(String, String)> {
        let core = self.core();
        let refuse = |why: String| Err(GatewayError::Worker(why));
        let state = core.shared.state();
        let is_app = |id| {
            let device = state.devices.get(&id);
            device.is_some_and(|device| device.kind == DeviceKind::App)
        };
        if !is_app(device) {
            return refuse("only an app can choose the gateway".into());
        }
        let (own, name) = (core.device_name(self.0.own), core.device_name(to));
        if to == self.0.own {
            return refuse(format!("{own} is the gateway already"));
        }
        if !core.links.contains_key(&to) {
            return Err(GatewayError::Offline(name));
        }
        let release = core
            .index
            .workers
            .get(&to)
            .map(|info| info.release.parse::<Version>());
        if matches!(release, Some(Ok(release)) if release < Version::own()) {
            // It might not understand what it's given.
            return refuse(format!(
                "{name} runs an older meh than {own}. Update it first"
            ));
        }
        let mut threads = core.index.threads.values();
        let running = threads.find(|listed| {
            let here = listed.worker == to || listed.worker == self.0.own;
            here && listed.summary.running
        });
        if let Some(listed) = running {
            let at = core.device_name(listed.worker);
            return refuse(format!(
                "{at} is running a thread. Wait for it to finish, or stop it"
            ));
        }
        Ok((own, name))
    }

    /// Take no more changes, until [`Self::carry_on`].
    pub fn hold(&self, name: &str) -> Result<()> {
        self.changing()?.moving = Moving::To(name.to_owned());
        Ok(())
    }

    /// Be there for nobody else, until [`Self::carry_on`].
    pub fn only(&self, before: DeviceId) {
        self.core().moving = Moving::From(before);
    }

    pub fn has_worker(&self, worker: Worker) {
        let _ = self.0.worker.set(worker);
    }

    /// The one in this program.
    pub fn worker(&self) -> Option<&Worker> {
        self.0.worker.get()
    }

    pub fn carry_on(&self) {
        self.core().moving = Moving::No;
    }

    pub async fn renewing(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.renewing.lock().await
    }

    /// Before the copy, so the new gateway's audit log has it too.
    pub fn note_move(&self, device: DeviceId, name: &str) {
        let what = format!("asked for {name} to be the gateway");
        self.audit(&mut self.core(), device, &what, false);
    }

    pub fn all_it_keeps(&self) -> Result<(Bytes, Lent)> {
        let core = self.core();
        let database = core.store.copy(&self.0.folder)?;
        Ok((Bytes(database), Lent(core.secrets.all())))
    }

    pub async fn hand(
        &self,
        worker: DeviceId,
        to: Moved,
        database: Bytes,
        secrets: Lent,
    ) -> Result<()> {
        let what = What::TakeOver {
            to: Box::new(to),
            database,
            secrets,
        };
        self.order(worker, self.0.own, what).await.map(drop)
    }

    /// From here on, send whoever asks to the new gateway.
    pub fn step_down(&self, to: Moved) {
        self.core().moving = Moving::Done(Box::new(to));
    }

    /// Send everyone to the new gateway, now and whenever they turn up.
    pub fn point_to(&self, to: Moved) {
        let to = Box::new(to);
        let core = &mut self.core();
        core.moving = Moving::Done(to.clone());
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(worker, None, What::Moved { to: to.clone() });
        }
        self.tell(News::Moved { to });
    }

    /// Whether it's there for `device`. Workers' links stay open while it's moving:
    /// that's how it's handed over.
    fn admits(&self, device: DeviceId, link: bool) -> Result<()> {
        match &self.core().moving {
            Moving::From(before) if *before == device => Ok(()),
            Moving::To(_) if link => Ok(()),
            moving => self.stays(moving),
        }
    }

    fn stays(&self, moving: &Moving) -> Result<()> {
        match moving {
            Moving::No => Ok(()),
            Moving::From(_) => Err(GatewayError::Moving(self.0.name.clone())),
            Moving::To(name) => Err(GatewayError::Moving(name.clone())),
            Moving::Done(to) => Err(GatewayError::Moved(to.clone())),
        }
    }

    /// For changing what it keeps. Whatever was asked for before a move started can get
    /// here after it, when it would only change what's left behind.
    fn changing(&self) -> Result<MutexGuard<'_, Core>> {
        let core = self.core();
        self.stays(&core.moving)?;
        Ok(core)
    }

    fn tell(&self, news: News) {
        // No receivers just means no app is open.
        let _ = self.0.news.send((None, news));
    }

    // Who's allowed in.

    /// Accept this code from one new device, replacing any earlier code.
    pub fn offer(&self, code: Code) {
        self.core().offer = Some(Offer::new(code, now_ms()));
    }

    /// Accept the code a new computer is showing (AD3).
    pub fn accept_code(&self, code: Code) {
        self.core().offer = Some(Offer::from_device(code, now_ms()));
    }

    fn asked_for_code(&self, device: DeviceId) {
        self.audit(&mut self.core(), device, "asked to add a device", false);
    }

    pub fn new_code(&self) -> NewCode {
        let code = Code::generate();
        let shown = code.reveal().to_owned();
        self.offer(code);
        let mut core = self.core();
        let addresses = core
            .shared
            .state()
            .devices
            .get(&self.0.own)
            .and_then(|device| device.gateway.as_ref())
            .map_or_else(Vec::new, |gateway| gateway.addresses.clone());
        core.attempts.clear();
        let expires_ms = now_ms() + meh_link::pairing::CODE_LIFETIME_MS;
        NewCode {
            code: shown,
            expires_ms,
            addresses,
        }
    }

    pub fn pair_start(&self, start: &PairStart) -> Result<PairStarted> {
        let mut core = self.changing()?;
        let offer = core.offer.as_mut().ok_or(PairError::Expired)?;
        let (attempt, message) = offer.answer(&start.message, start.own_code, now_ms())?;
        let id = secret();
        core.attempts.insert(id.clone(), attempt);
        Ok(PairStarted {
            attempt: id,
            message,
        })
    }

    pub fn pair_finish(&self, finish: &PairFinish) -> Result<PairFinished> {
        let mut core = self.changing()?;
        let attempt = core
            .attempts
            .remove(&finish.attempt)
            .ok_or(PairError::Expired)?;
        // Another device may have used the code since this one started.
        if core.offer.is_none() {
            return Err(PairError::Expired.into());
        }
        let own = self.0.certificate.fingerprint();
        let (gateway, key) = (self.0.own, self.0.key.public());
        let device = finish.introduction.clone();
        let another = another_name(&core.index.state, &device);
        let welcome = Welcome {
            gateway,
            key,
            name: self.0.name.clone(),
            you_are: another.clone(),
        };
        let confirmation = attempt.accept(own, &device, &finish.confirmation, &welcome)?;
        core.offer = None;
        core.attempts.clear();
        let id = device.id;
        let op = Op::Device { device };
        let what = op.describe(&core.index.state);
        let signed = core.shared.sign(op, &self.0.key, now_ms());
        self.accept(&mut core, &signed)?;
        self.note(&core, id, &what, false);
        if let Some(name) = another {
            let op = Op::DeviceName { id, name };
            let signed = core.shared.sign(op, &self.0.key, now_ms());
            self.accept(&mut core, &signed)?;
        }
        Ok(PairFinished {
            welcome,
            confirmation,
        })
    }

    pub fn challenge(&self) -> Challenge {
        let challenge = rand::random::<[u8; 32]>().to_vec();
        let mut core = self.core();
        core.challenges.retain(|_, until| *until > Instant::now());
        core.challenges
            .insert(challenge.clone(), Instant::now() + CHALLENGE_LIFE);
        Challenge {
            challenge: Bytes(challenge),
        }
    }

    pub fn sign_in(&self, sign_in: &SignIn) -> Result<Token> {
        let mut core = self.core();
        let until = core.challenges.remove(&sign_in.challenge.0);
        until
            .filter(|until| *until > Instant::now())
            .ok_or(GatewayError::SignedOut)?;
        let device = core.shared.state().devices.get(&sign_in.device);
        let key = device.ok_or(GatewayError::NotPaired)?.key;
        let proof = proof_of_key(self.0.own, &sign_in.challenge);
        key.verify(Purpose::SignIn, &proof, &sign_in.signature.0)
            .map_err(|_| GatewayError::NotPaired)?;
        core.tokens.retain(|_, (_, until)| *until > Instant::now());
        let token = secret();
        core.tokens
            .insert(token.clone(), (sign_in.device, Instant::now() + TOKEN_LIFE));
        Ok(Token {
            token,
            expires_in_ms: TOKEN_LIFE.as_millis() as u64,
        })
    }

    pub fn check(&self, token: &str) -> Result<DeviceId> {
        let core = self.core();
        let (device, until) = core.tokens.get(token).ok_or(GatewayError::SignedOut)?;
        if *until <= Instant::now() {
            return Err(GatewayError::SignedOut);
        }
        Ok(*device)
    }

    /// Resolves when the device is removed.
    fn session(&self, device: DeviceId) -> watch::Receiver<()> {
        self.core()
            .sessions
            .entry(device)
            .or_insert_with(|| watch::channel(()).0)
            .subscribe()
    }

    // What's shared.

    pub fn index(&self) -> Index {
        self.core().index.clone()
    }

    /// Everything, then every change, with nothing missed in between.
    fn news(&self) -> (Index, broadcast::Receiver<(Option<DeviceId>, News)>) {
        let core = self.core();
        (core.index.clone(), self.0.news.subscribe())
    }

    pub fn change(&self, device: DeviceId, changes: &[Signed]) -> Result<()> {
        let mut core = self.changing()?;
        for signed in changes {
            let before = core.index.state.clone();
            self.accept(&mut core, signed)?;
            if core.index.state == before {
                continue;
            }
            let change = serde_json::from_str::<Change>(&signed.change);
            let what = change.map_or_else(
                |_| "changed settings".into(),
                |change| change.op.describe(&before),
            );
            self.audit(&mut core, device, &what, false);
        }
        Ok(())
    }

    /// Make a change as this gateway.
    pub fn set(&self, op: Op) -> Result<()> {
        let mut core = self.core();
        let signed = core.shared.sign(op, &self.0.key, now_ms());
        self.accept(&mut core, &signed)
    }

    fn accept(&self, core: &mut Core, signed: &Signed) -> Result<()> {
        let Some(slot) = core.shared.accept(signed, now_ms())? else {
            return Ok(());
        };
        core.store.put_change(&slot, signed)?;
        let before = std::mem::replace(&mut core.index.state, core.shared.state().clone());
        for removed in before.profiles.into_keys() {
            if !core.index.state.profiles.contains_key(&removed) {
                core.store.remove_quota(removed)?;
                core.index.quotas.remove(&removed);
            }
        }
        for removed in before.devices.into_keys() {
            if !core.index.state.devices.contains_key(&removed) {
                self.cut_off(core, removed)?;
            }
        }
        core.index.newest = core.shared.newest();
        let (state, newest) = (Box::new(core.index.state.clone()), core.index.newest);
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(
                worker,
                None,
                What::State {
                    state: state.clone(),
                },
            );
        }
        self.tell(News::State { state, newest });
        self.settle(core)
    }

    /// Keep the secrets that are used now, and give each worker those it has a use for.
    fn settle(&self, core: &mut Core) -> Result<()> {
        let before = core.secrets.chatgpts();
        let sign_ins = core.secrets.sign_ins();
        let settled = core
            .secrets
            .settle(&core.index.state, &mut core.new_secrets);
        core.lend();
        for (name, kept) in before {
            if core.secrets.get(&name).is_none()
                && let Some(session) = Session::read(&kept)
            {
                self.revoke(session);
            }
        }
        for (name, kept) in sign_ins {
            if core.secrets.get(&name).is_none()
                && let Some(session) = sign_in::Session::read(&kept)
            {
                self.end_sign_in(session);
            }
        }
        self.show_sign_ins(core);
        Ok(settled?)
    }

    fn revoke(&self, session: Session) {
        let gateway = self.clone();
        tokio::spawn(async move {
            if let Err(error) = gateway.0.openai.revoke(&session).await {
                tracing::warn!("exception.message" = %error, "couldn't end a ChatGPT sign-in");
            }
        });
    }

    /// The page to open for signing in with ChatGPT.
    pub async fn begin_chatgpt(
        &self,
        device: DeviceId,
        start: StartChatGpt,
    ) -> Result<ChatGptStarted> {
        let again = {
            let mut core = self.core();
            self.audit(&mut core, device, "started signing in to ChatGPT", false);
            let profile = start
                .again
                .and_then(|id| core.index.state.profiles.get(&id));
            let kept = profile.and_then(key_of).filter(|name| is_chatgpt(name));
            kept.and_then(|name| Session::read(&core.secrets.get(&name)?))
        };
        // A stable name for this gateway that says nothing about it, made the way OpenAI
        // suggests (RFC 9278).
        let host = self.0.key.public().thumbprint();
        let begun = self.0.openai.begin(start.redirect, &host, again).await?;
        let (url, attempt) = begun;
        self.core().chatgpts.insert(device, attempt);
        Ok(ChatGptStarted { url })
    }

    /// Keeps the sign-in once a profile uses it, which for a new one is a moment later.
    pub async fn finish_chatgpt(&self, device: DeviceId, finish: FinishChatGpt) -> Result<Value> {
        let attempt = self.core().chatgpts.remove(&device).ok_or_else(|| {
            chatgpt::Error::Refused("that sign-in isn't open any more. Start again".to_owned())
        })?;
        let session = self.0.openai.finish(attempt, &finish.back).await?;
        let name = chatgpt_name(&session.id);
        let lent = session
            .access()
            .map(|token| (name.clone(), token.to_owned()));
        let what = What::TryChatGpt {
            account: Account::ChatGpt {
                id: session.id.clone(),
                email: session.email.clone(),
            },
            lent: Lent(lent.into_iter().collect()),
        };
        {
            let _one = self.0.renewing.lock().await;
            let mut core = self.changing()?;
            core.new_secrets.insert(name, session.kept());
            self.settle(&mut core)?;
        }
        self.order(finish.worker, device, what).await
    }

    /// Act as if every ChatGPT sign-in ends soon, for tests that can't wait an hour.
    #[doc(hidden)]
    pub fn end_chatgpts_soon(&self) {
        let core = self.core();
        for (name, kept) in core.secrets.chatgpts() {
            if let Some(mut session) = Session::read(&kept) {
                session.end_soon();
                let _ = core.secrets.set(&name, &session.kept());
            }
        }
    }

    /// Renew sign-ins to ChatGPT before they end, and lend out the new tokens.
    pub async fn renew_chatgpts(&self) {
        let _one = self.0.renewing.lock().await;
        // The new gateway has them now.
        let Ok(kept) = self.changing().map(|core| core.secrets.chatgpts()) else {
            return;
        };
        for (name, kept) in kept {
            let Some(mut session) = Session::read(&kept).filter(Session::needs_renewing) else {
                continue;
            };
            match self.0.openai.renew(&mut session).await {
                Ok(()) => {}
                Err(chatgpt::Error::Over) => session.end(),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't renew a ChatGPT sign-in");
                    continue;
                }
            }
            let mut core = self.core();
            if core.secrets.get(&name).is_none() {
                // Its profile was removed meanwhile.
                self.revoke(session);
                continue;
            }
            if let Err(error) = core.secrets.set(&name, &session.kept()) {
                tracing::error!("exception.message" = %error, "couldn't save a ChatGPT sign-in");
            }
            core.lend();
        }
    }

    /// For one of a project's MCP servers. Kept here, and lent to the computers that can
    /// run the project (GW29).
    pub fn set_secret(
        &self,
        device: DeviceId,
        project: ProjectId,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let mut core = self.changing()?;
        let own = secret_name(project, name);
        if value.is_empty() {
            core.new_secrets.remove(&own);
            core.secrets.set(&own, "")?;
        } else {
            core.new_secrets.insert(own, value.to_owned());
        }
        let place = core.index.state.projects.get(&project);
        let place = place.map_or("a project", |project| &project.name);
        let what = format!("set {name} for {place}");
        self.audit(&mut core, device, &what, false);
        self.settle(&mut core)
    }

    /// Removing a device takes effect here at once (GW15).
    fn cut_off(&self, core: &mut Core, device: DeviceId) -> Result<()> {
        core.tokens.retain(|_, (holder, _)| *holder != device);
        core.sessions.remove(&device);
        core.links.remove(&device);
        core.store.remove_worker(device)?;
        core.index.workers.remove(&device);
        let its = |(id, listed): (&ThreadId, &Listed)| (listed.worker == device).then_some(*id);
        for thread in core
            .index
            .threads
            .iter()
            .filter_map(its)
            .collect::<Vec<_>>()
        {
            self.forget(core, thread)?;
        }
        Ok(())
    }

    /// Note what an app did, and that somebody is using it.
    fn audit(&self, core: &mut Core, device: DeviceId, what: &str, ongoing: bool) {
        core.used.insert(device, Instant::now());
        self.note(core, device, what, ongoing);
    }

    /// Note what a device did by itself.
    fn note(&self, core: &Core, device: DeviceId, what: &str, ongoing: bool) {
        if let Err(error) = core.store.audit(now_ms(), device, what, ongoing) {
            tracing::error!("exception.message" = %error, "couldn't write the audit log");
        }
    }

    pub fn audited(&self, limit: u32) -> Result<Vec<Audited>> {
        Ok(self.core().store.audited(limit)?)
    }

    // The way to workers.

    /// A worker connected. Everything it's told comes out of the receiver.
    pub fn link(&self, worker: DeviceId) -> (u64, mpsc::UnboundedReceiver<Order>) {
        let mut core = self.core();
        let id = core.next();
        let (orders, received) = mpsc::unbounded_channel();
        // Replacing an older link drops its pending replies, which fails them.
        let link = Link {
            id,
            orders,
            pending: HashMap::new(),
            heard: Instant::now(),
            lent: None,
        };
        core.links.insert(worker, link);
        let state = Box::new(core.index.state.clone());
        let _ = core.send(worker, None, What::State { state });
        core.lend();
        (id, received)
    }

    pub fn unlink(&self, worker: DeviceId, link: u64) {
        let mut core = self.core();
        if core
            .links
            .get(&worker)
            .is_none_or(|current| current.id != link)
        {
            return;
        }
        core.links.remove(&worker);
        if let Some(info) = core.index.workers.get_mut(&worker) {
            (info.online, info.gone_ms) = (false, Some(now_ms()));
            let info = info.clone();
            if let Err(error) = core.store.put_worker(worker, &info) {
                tracing::error!(
                    "exception.message" = format!("{error:#}"),
                    "couldn't save when a computer left"
                );
            }
            self.tell(News::Worker {
                worker,
                info: Box::new(info),
            });
        }
        self.wake(&core, worker, &Wake::News(ThreadNews::Offline));
    }

    /// Drop workers that went quiet without hanging up, such as a closed laptop.
    pub fn drop_silent(&self) {
        let silent = |link: &Link| link.heard.elapsed() > WORKER_SILENCE;
        let gone: Vec<_> = {
            let core = self.core();
            core.links
                .iter()
                .filter(|(_, l)| silent(l))
                .map(|(id, l)| (*id, l.id))
                .collect()
        };
        gone.into_iter()
            .for_each(|(worker, link)| self.unlink(worker, link));
    }

    fn wake(&self, core: &Core, worker: DeviceId, wake: &Wake) {
        for (thread, watched) in &core.watches {
            if core
                .index
                .threads
                .get(thread)
                .is_some_and(|listed| listed.worker == worker)
            {
                let _ = watched.wake.send(wake.clone());
            }
        }
    }

    /// Take what a worker says. False if this link has been replaced.
    pub fn report(&self, worker: DeviceId, link: u64, reports: Vec<Report>) -> Result<bool> {
        let mut core = self.core();
        match core.links.get_mut(&worker) {
            Some(current) if current.id == link => current.heard = Instant::now(),
            _ => return Ok(false),
        }
        for report in reports {
            self.take(&mut core, worker, report)?;
        }
        Ok(true)
    }

    fn take(&self, core: &mut Core, worker: DeviceId, report: Report) -> Result<()> {
        // A worker speaks only for its own threads.
        let owns = |core: &Core, thread: ThreadId| {
            core.index
                .threads
                .get(&thread)
                .is_none_or(|listed| listed.worker == worker)
        };
        match report {
            Report::Hello { info, threads } => {
                self.set_info(core, worker, info)?;
                let gone =
                    core.index.threads.iter().filter(|(id, listed)| {
                        listed.worker == worker && !threads.contains_key(id)
                    });
                for thread in gone.map(|(id, _)| *id).collect::<Vec<_>>() {
                    self.forget(core, thread)?;
                }
                let deletions = core.store.deletions(worker)?;
                for (thread, (project, summary)) in threads {
                    if owns(core, thread) && !deletions.contains(&thread) {
                        self.list(
                            core,
                            thread,
                            Listed {
                                worker,
                                project,
                                summary,
                            },
                        )?;
                    }
                }
                for thread in deletions {
                    let what = What::Thread {
                        thread,
                        command: ThreadCommand::Delete,
                    };
                    let _ = core.send(worker, None, what);
                }
                let watched = core.watches.keys().copied().filter(|id| {
                    core.index
                        .threads
                        .get(id)
                        .is_some_and(|listed| listed.worker == worker)
                });
                for thread in watched.collect::<Vec<_>>() {
                    let _ = core.send(
                        worker,
                        None,
                        What::Watch {
                            thread,
                            watch: true,
                        },
                    );
                }
                self.archive_along(core, |_, child| child.worker == worker);
                self.wake(core, worker, &Wake::Back);
            }
            Report::Info { info } => self.set_info(core, worker, info)?,
            Report::Answer { order, result } => {
                let link = core.links.get_mut(&worker);
                if let Some(reply) = link.and_then(|link| link.pending.remove(&order)) {
                    let _ = reply.send(result);
                }
            }
            Report::Thread {
                thread,
                project,
                summary,
            } if owns(core, thread) => {
                self.list(
                    core,
                    thread,
                    Listed {
                        worker,
                        project,
                        summary: *summary,
                    },
                )?;
            }
            Report::ThreadGone { thread } if owns(core, thread) => {
                core.store.deleted(thread)?;
                self.forget(core, thread)?;
            }
            Report::Event { thread, event } if owns(core, thread) => {
                if let Some(watched) = core.watches.get(&thread) {
                    let _ = watched.wake.send(Wake::News(ThreadNews::Event { event }));
                }
            }
            Report::Live { thread, live } if owns(core, thread) => {
                if let Some(watched) = core.watches.get(&thread) {
                    let _ = watched.wake.send(Wake::News(ThreadNews::Live { live }));
                }
            }
            Report::Quota { profile, readings } => self.quota(core, profile, readings),
            Report::Alert { thread, why, text } if owns(core, thread) => {
                self.alert(core, thread, why, text);
            }
            Report::Ask { ask, what } => {
                let gateway = self.clone();
                // Most of these are for another computer to answer.
                tokio::spawn(async move {
                    let result = gateway
                        .answer(worker, what)
                        .await
                        .map_err(|error| error.to_string());
                    let _ = gateway
                        .core()
                        .send(worker, None, What::Answered { ask, result });
                });
            }
            Report::Terminal { terminal, chunk } => {
                if let Some(watchers) = core.terminals.get(&terminal) {
                    let _ = watchers.send(chunk);
                }
            }
            // About a thread that belongs to another worker.
            _ => {}
        }
        Ok(())
    }

    fn set_info(&self, core: &mut Core, worker: DeviceId, mut info: WorkerInfo) -> Result<()> {
        (info.online, info.gone_ms) = (true, None);
        core.store.put_worker(worker, &info)?;
        core.index.workers.insert(worker, info.clone());
        // Its tags and projects decide what it's lent.
        core.lend();
        let unknown = |id: &_| {
            core.shared
                .state()
                .projects
                .get(id)
                .is_some_and(|p| p.remote.is_none())
        };
        let remotes: Vec<_> = info
            .remotes
            .clone()
            .into_iter()
            .filter(|(id, _)| unknown(id))
            .collect();
        self.tell(News::Worker {
            worker,
            info: Box::new(info),
        });
        for (id, remote) in remotes {
            let op = Op::ProjectRemote {
                id,
                remote: Some(remote),
            };
            let signed = core.shared.sign(op, &self.0.key, now_ms());
            self.accept(core, &signed)?;
        }
        Ok(())
    }

    fn list(&self, core: &mut Core, thread: ThreadId, listed: Listed) -> Result<()> {
        if core.index.threads.get(&thread) == Some(&listed) {
            return Ok(());
        }
        core.store.put_thread(thread, &listed)?;
        let archived = |listed: &Listed| listed.summary.archived.is_some();
        let is = archived(&listed);
        let was = core
            .index
            .threads
            .insert(thread, listed.clone())
            .is_some_and(|before| archived(&before));
        self.tell(News::Thread {
            thread,
            listed: Box::new(listed),
        });
        if is && !was {
            self.archive_along(core, |parent, _| parent == thread);
        }
        Ok(())
    }

    /// Subthreads go along with their parent (R4). A worker sees to those on the same
    /// computer; these are the others.
    fn archive_along(&self, core: &mut Core, among: impl Fn(ThreadId, &Listed) -> bool) {
        let threads = &core.index.threads;
        let due = threads.iter().filter_map(|(id, child)| {
            let above = child.summary.parent?;
            let parent = threads.get(&above)?;
            // One you talked to since then was brought back on purpose.
            let before = child.summary.last_active_ms <= parent.summary.archived_at_ms?;
            let left = parent.worker != child.worker && child.summary.archived.is_none();
            (before && left && among(above, child)).then_some((child.worker, *id))
        });
        for (worker, thread) in due.collect::<Vec<_>>() {
            // If it's offline, this happens when it's back.
            let _ = core.send(worker, None, What::ArchiveWithParent { thread });
        }
    }

    fn forget(&self, core: &mut Core, thread: ThreadId) -> Result<()> {
        core.store.remove_thread(thread)?;
        core.index.threads.remove(&thread);
        if let Some(watched) = core.watches.get(&thread) {
            let _ = watched.wake.send(Wake::News(ThreadNews::Gone));
        }
        self.tell(News::ThreadGone { thread });
        Ok(())
    }

    /// One account has one quota, whichever worker heard about it (Q5). Agents only say
    /// while they run, so it's kept for after a restart.
    fn quota(&self, core: &mut Core, profile: ProfileId, readings: Vec<Reading>) {
        let held = core.index.quotas.entry(profile).or_default();
        for new in readings {
            match held
                .iter_mut()
                .find(|r| r.limit == new.limit && r.window == new.window)
            {
                Some(old) if old.as_of_ms > new.as_of_ms => {}
                Some(old) => *old = new,
                None => held.push(new),
            }
        }
        let readings = held.clone();
        if let Err(error) = core.store.put_quota(profile, &readings) {
            tracing::error!("exception.message" = %error, "couldn't save a quota");
        }
        self.tell(News::Quota { profile, readings });
    }

    /// Goes to the app used last, of those that are open (GW9).
    fn alert(&self, core: &Core, thread: ThreadId, why: Why, text: String) {
        let has_a_screen = |id: &DeviceId| {
            let device = core.index.state.devices.get(id);
            device.is_some_and(|its| matches!(its.kind, DeviceKind::App | DeviceKind::Phone))
        };
        let open = |id: &DeviceId| {
            has_a_screen(id)
                && core
                    .sessions
                    .get(id)
                    .is_some_and(|s| s.receiver_count() > 0)
        };
        let app = core
            .used
            .iter()
            .filter(|(id, _)| open(id))
            .max_by_key(|(_, at)| **at);
        if let Some((app, _)) = app {
            let _ = self
                .0
                .news
                .send((Some(*app), News::Alert { thread, why, text }));
        }
    }

    async fn order(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        what: What,
    ) -> Result<Value> {
        let (wait, name) = {
            let mut core = self.core();
            (
                core.send(worker, device.into(), what)?,
                core.device_name(worker),
            )
        };
        match tokio::time::timeout(ORDER_LIMIT, wait).await {
            Ok(Ok(result)) => result.map_err(GatewayError::Worker),
            // The link went away before it answered.
            Ok(Err(_)) => Err(GatewayError::Offline(name)),
            Err(_) => Err(GatewayError::Worker(format!(
                "{name} took too long to answer"
            ))),
        }
    }

    fn worker_of(&self, thread: ThreadId) -> Result<DeviceId> {
        let core = self.core();
        Ok(core
            .index
            .threads
            .get(&thread)
            .ok_or(GatewayError::NoThread)?
            .worker)
    }

    pub async fn start(&self, device: DeviceId, start: StartThread) -> Result<Value> {
        self.audit(
            &mut self.core(),
            device,
            &format!("started thread {}", start.id),
            false,
        );
        let id = start.id;
        self.begin(Some(device), start, None).await?;
        Ok(json!(id))
    }

    /// Start a thread on a computer that fits, and say which.
    async fn begin(
        &self,
        device: Option<DeviceId>,
        mut start: StartThread,
        from: Option<Commits>,
    ) -> Result<DeviceId> {
        let id = start.id;
        let worker = {
            let mut core = self.core();
            let known = core.index.threads.get(&id).map(|listed| listed.worker);
            let worker = match known.or_else(|| core.placed.get(&id).copied()) {
                Some(worker) => worker,
                None => place::pick(&core.index, start.project, start.profile, &start.on)
                    .map_err(GatewayError::Worker)?,
            };
            core.placed.insert(id, worker);
            worker
        };
        start.on = Where::Computer { id: worker };
        let result = self
            .order(
                worker,
                device,
                What::Start {
                    start: Box::new(start),
                    from,
                },
            )
            .await;
        // It said no, so another one may be asked. One that went away may have started it.
        if let Err(GatewayError::Worker(_)) = &result {
            self.core().placed.remove(&id);
        }
        result.map(|_| worker)
    }

    /// What a worker wants to know or have done, for the agents it runs.
    async fn answer(&self, worker: DeviceId, what: Ask) -> Result<Value> {
        match what {
            Ask::Computers { project } => {
                let core = self.core();
                let gone = |id: DeviceId| core.index.workers.get(&id)?.gone_ms;
                let all = place::computers(&core.index, project).into_iter();
                let all = all.map(|computer| {
                    let mut known = json!(computer);
                    known["gone_ms"] = json!(gone(computer.id));
                    known
                });
                Ok(all.collect())
            }
            Ask::Threads { project } => {
                let core = self.core();
                let its = core
                    .index
                    .threads
                    .iter()
                    .filter(|(_, listed)| listed.project == project);
                let its = its.map(|(id, listed)| {
                    let worker = core.index.workers.get(&listed.worker);
                    let mut known = json!(listed);
                    known["branch"] = json!(worker.and_then(|its| its.branches.get(id)));
                    (id.to_string(), known)
                });
                Ok(Value::Object(its.collect()))
            }
            Ask::Start { start, from } => {
                self.note(
                    &self.core(),
                    worker,
                    &format!("started subthread {}", start.id),
                    false,
                );
                self.begin(None, *start, Some(from))
                    .await
                    .map(|worker| json!(worker))
            }
            Ask::Thread { thread, command } => {
                self.order(
                    self.worker_of(thread)?,
                    None,
                    What::Thread { thread, command },
                )
                .await
            }
            Ask::Describe { thread, limit } => {
                self.order(
                    self.worker_of(thread)?,
                    None,
                    What::Describe { thread, limit },
                )
                .await
            }
            Ask::Commits { thread } => {
                self.order(self.worker_of(thread)?, None, What::Commits { thread })
                    .await
            }
            Ask::Finished { finished } => match self.worker_of(finished.parent) {
                Ok(worker) => self.order(worker, None, What::Finished { finished }).await,
                // It was deleted, so nobody needs to hear.
                Err(_) => Ok(Value::Null),
            },
        }
    }

    pub async fn command(
        &self,
        device: DeviceId,
        thread: ThreadId,
        command: ThreadCommand,
    ) -> Result<Value> {
        let worker = self.worker_of(thread)?;
        let did = match &command {
            ThreadCommand::Send { .. } => "sent a message to",
            ThreadCommand::Edit { .. } => "changed a queued message in",
            ThreadCommand::Remove { .. } => "removed a queued message from",
            ThreadCommand::CancelWait { .. } => "cancelled a wait in",
            ThreadCommand::Interrupt => "interrupted",
            ThreadCommand::Answer { .. } => "answered",
            ThreadCommand::Choose { .. } => "changed the model of",
            ThreadCommand::Rename { .. } => "renamed",
            ThreadCommand::DontResume => "told not to resume",
            ThreadCommand::Pin { pinned: true } => "pinned",
            ThreadCommand::Pin { pinned: false } => "unpinned",
            ThreadCommand::Archive => "archived",
            ThreadCommand::Restore => "restored",
            ThreadCommand::Keep => "kept",
            ThreadCommand::Delete => "deleted",
            ThreadCommand::Panel { panel, action } if !action.is_null() => {
                &format!("used {panel} in")
            }
            // Only looking. Apps do these by themselves, so they'd bury the rest.
            ThreadCommand::App { .. } => "used an inline app in",
            ThreadCommand::Panel { .. } | ThreadCommand::Panels | ThreadCommand::Fetch { .. } => "",
        };
        if !did.is_empty() {
            let core = &mut self.core();
            let title = core
                .index
                .threads
                .get(&thread)
                .map_or("", |listed| &listed.summary.title);
            let what = format!("{did} thread {thread} \"{title}\"");
            self.audit(
                core,
                device,
                &what,
                matches!(
                    command,
                    ThreadCommand::Panel { .. } | ThreadCommand::App { .. }
                ),
            );
        }
        // Subthreads follow their parent (R4). When it comes back, so do the ones that
        // went because of it.
        let below: Vec<_> = if matches!(command, ThreadCommand::Delete | ThreadCommand::Restore) {
            let threads = &self.core().index.threads;
            let below = family(threads, thread)
                .into_iter()
                .map(|id| (id, &threads[&id]));
            let follows = |child: &Listed| {
                command == ThreadCommand::Delete
                    || child.summary.archived == Some(Archived::WithParent)
            };
            below
                .filter(|(_, child)| follows(child))
                .map(|(id, child)| (id, child.worker))
                .collect()
        } else {
            vec![]
        };
        let result = self
            .tell_thread(worker, device, thread, command.clone())
            .await?;
        for (child, worker) in below {
            if let Err(error) = self
                .tell_thread(worker, device, child, command.clone())
                .await
            {
                tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %child, "a subthread didn't follow its parent");
            }
        }
        Ok(result)
    }

    async fn tell_thread(
        &self,
        worker: DeviceId,
        device: DeviceId,
        thread: ThreadId,
        command: ThreadCommand,
    ) -> Result<Value> {
        let deleting = command == ThreadCommand::Delete;
        match self
            .order(worker, device, What::Thread { thread, command })
            .await
        {
            // It happens when that computer is back.
            Err(GatewayError::Offline(_)) if deleting => {
                let mut core = self.core();
                core.store.mark_deleted(thread, worker)?;
                self.forget(&mut core, thread)?;
                Ok(Value::Null)
            }
            result => result,
        }
    }

    pub async fn ask_worker(
        &self,
        device: DeviceId,
        worker: DeviceId,
        command: WorkerCommand,
    ) -> Result<Value> {
        if let Some(did) = command.describe() {
            let core = &mut self.core();
            let what = format!("{did} on {}", core.device_name(worker));
            self.audit(
                core,
                device,
                &what,
                matches!(command, WorkerCommand::Terminal { .. }),
            );
        }
        let key = match &command {
            WorkerCommand::SetKey { harness, key } => match Account::key(key.trim()) {
                Account::ApiKey { ends, .. } => {
                    Some((key_name(*harness, &ends), key.trim().to_owned()))
                }
                Account::Subscription { .. } | Account::ChatGpt { .. } => None,
            },
            _ => None,
        };
        let reply = self.order(worker, device, What::Worker { command }).await?;
        // It works, or that computer would have refused it.
        if let Some((name, key)) = key {
            let mut core = self.changing()?;
            core.new_secrets.insert(name, key);
            self.settle(&mut core)?;
        }
        Ok(reply)
    }

    pub async fn blob(&self, device: DeviceId, thread: ThreadId, blob: BlobId) -> Result<Value> {
        self.order(self.worker_of(thread)?, device, What::Blob { thread, blob })
            .await
    }

    pub async fn events(
        &self,
        device: DeviceId,
        thread: ThreadId,
        after: u64,
        limit: usize,
    ) -> Result<Vec<Event>> {
        let what = What::Read {
            thread,
            after,
            limit: limit.min(PAGE),
        };
        let page = self.order(self.worker_of(thread)?, device, what).await?;
        serde_json::from_value(page).map_err(|e| GatewayError::Worker(e.to_string()))
    }

    /// A terminal's output from now on.
    fn terminal(&self, terminal: &str) -> broadcast::Receiver<TerminalChunk> {
        let mut core = self.core();
        core.terminals
            .retain(|_, watchers| watchers.receiver_count() > 0);
        let watchers = core.terminals.entry(terminal.to_owned());
        watchers
            .or_insert_with(|| broadcast::channel(256).0)
            .subscribe()
    }

    // Following one thread.

    fn watch(&self, thread: ThreadId) -> Result<Watching> {
        let mut core = self.core();
        let worker = core
            .index
            .threads
            .get(&thread)
            .ok_or(GatewayError::NoThread)?
            .worker;
        let watched = core.watches.entry(thread).or_insert_with(|| Watched {
            apps: 0,
            wake: broadcast::channel(1024).0,
        });
        watched.apps += 1;
        let (first, wake) = (watched.apps == 1, watched.wake.subscribe());
        if first {
            let _ = core.send(
                worker,
                None,
                What::Watch {
                    thread,
                    watch: true,
                },
            );
        }
        drop(core);
        Ok(Watching {
            gateway: self.clone(),
            thread,
            worker,
            wake,
        })
    }

    /// Everything after event `last`, then whatever happens next. Ends when `out`
    /// closes or the thread is gone.
    async fn follow(
        &self,
        device: DeviceId,
        thread: ThreadId,
        mut last: u64,
        out: mpsc::Sender<ThreadNews>,
    ) -> Result<()> {
        // Watch before reading, so nothing can happen in between unseen.
        let mut watching = self.watch(thread)?;
        loop {
            let state = match self.catch_up(device, thread, &mut last, &out).await {
                Ok(()) => ThreadNews::CaughtUp,
                Err(GatewayError::Offline(_)) => ThreadNews::Offline,
                Err(error) => return Err(error),
            };
            if out.send(state).await.is_err() {
                return Ok(());
            }
            loop {
                let wake = tokio::select! {
                    wake = watching.wake.recv() => wake,
                    () = out.closed() => return Ok(()),
                };
                let news = match wake {
                    Ok(Wake::News(news)) => news,
                    Ok(Wake::Back) | Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                };
                if let ThreadNews::Event { event } = &news {
                    if event.seq <= last {
                        continue;
                    }
                    if event.seq != last + 1 {
                        break;
                    }
                    last = event.seq;
                }
                let gone = news == ThreadNews::Gone;
                if out.send(news).await.is_err() || gone {
                    return Ok(());
                }
            }
        }
    }

    async fn catch_up(
        &self,
        device: DeviceId,
        thread: ThreadId,
        last: &mut u64,
        out: &mpsc::Sender<ThreadNews>,
    ) -> Result<()> {
        loop {
            let page = self.events(device, thread, *last, PAGE).await?;
            let Some(end) = page.last() else {
                return Ok(());
            };
            *last = end.seq;
            for event in page {
                if out.send(ThreadNews::Event { event }).await.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

/// An app has a thread on screen. Dropping it tells the worker when nobody does.
struct Watching {
    gateway: Gateway,
    thread: ThreadId,
    worker: DeviceId,
    wake: broadcast::Receiver<Wake>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut core = self.gateway.core();
        let Some(watched) = core.watches.get_mut(&self.thread) else {
            return;
        };
        watched.apps -= 1;
        if watched.apps == 0 {
            core.watches.remove(&self.thread);
            let what = What::Watch {
                thread: self.thread,
                watch: false,
            };
            let _ = core.send(self.worker, None, what);
        }
    }
}

/// Computers are named after themselves, and two can have the same idea.
fn another_name(state: &State, device: &Introduction) -> Option<String> {
    let taken = |name: &str| {
        let mut others = state.devices.iter();
        others
            .any(|(id, other)| *id != device.id && other.kind == device.kind && other.name == name)
    };
    let mut names = (2..).map(|n| format!("{} {n}", device.name));
    taken(&device.name)
        .then(|| names.find(|name| !taken(name)))
        .flatten()
}
