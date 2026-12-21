#[cfg(test)]
pub mod tests;

use super::{
    State,
    state::{could_try, show_each},
    store, tools_described, trying, was_removed, whose_is,
};
use crate::{
    connectors::{
        Learned, Secrets, Serving, Source, Spoke, calling::Calling, described::Described, services,
        serving, tried::Tried,
    },
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::{Tx, db::json},
        shared::{api::once, sign_ins},
    },
    mcp::{self, Address, Answer, Client, Hidden, Listed, Place, Refusal, Room, skills},
    now_ms,
    packs::as_text,
    rpc,
    store::connector_calls::{self, Called},
};
use axum::response::Response;
use meh_link::{
    api::{
        ConnectorUse,
        calls::{Call, Did},
        mcp::AskConnector,
        tools::ConnectorTools,
    },
    place,
    shared::{McpServer, State as Settings, Whose},
};
use meh_proto::{
    extension::{ExtensionId, ours_in},
    id::{DeviceId, ProjectId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Semaphore, broadcast::error::RecvError::Closed, watch},
    time::timeout,
};
use tracing::Instrument;

const CALLS_AT_ONCE: usize = 32;
const BYTES_AT_ONCE: usize = 64 * 1024 * 1024;
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);
const LOOKING_AGAIN: Duration = Duration::from_secs(5);
const LISTED_WITHIN: Duration = Duration::from_secs(10);
const IS_OFF: &str = "it's turned off";
const NO_WAY_THERE: &str = "meh can't reach the internet from here";
pub(super) const NOBODY_LOOKED: &str = "nobody has looked at its tools yet";
const NOT_THERE: &str = "it was removed or changed since this agent started";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Services {
    known: BTreeMap<String, Known>,
    called: BTreeMap<Whose, Called>,
    live: Live,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Known {
    pub(super) learned: Option<Arc<Learned>>,
    pub(super) tried: Tried,
    pub(super) spoke: Option<Spoke>,
}

#[derive(Clone, Default)]
struct Live(Arc<Mutex<HashMap<String, Arc<Service>>>>);

impl fmt::Debug for Live {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Live")
    }
}

impl PartialEq for Live {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

type Connected = (BTreeMap<String, String>, Arc<Client>);

struct Service {
    over: watch::Sender<bool>,
    calls: Semaphore,
    room: Room,
    client: tokio::sync::Mutex<Option<Connected>>,
    looking: tokio::sync::Mutex<()>,
}

impl Default for Service {
    fn default() -> Self {
        Self {
            over: watch::Sender::new(false),
            calls: Semaphore::new(CALLS_AT_ONCE),
            room: Room::of(BYTES_AT_ONCE),
            client: tokio::sync::Mutex::default(),
            looking: tokio::sync::Mutex::default(),
        }
    }
}

impl Services {
    pub(super) fn load(tx: &Tx) -> Result<Self> {
        Ok(Self {
            known: store::services(tx)?,
            called: store::counted(tx, now_ms()).map_err(crate::gateway::StoreError::from)?,
            live: Live::default(),
        })
    }

    pub(super) fn learned(&self, serving: &Serving) -> Option<Arc<Learned>> {
        self.known.get(&serving.key())?.learned.clone()
    }

    pub(super) fn last_called(&self, whose: Whose) -> Option<u64> {
        self.called.get(&whose)?.last_ms
    }

    fn live(&self, key: &str) -> Arc<Service> {
        let mut all = self.live.0.lock().unwrap();
        all.entry(key.to_owned()).or_default().clone()
    }

    pub(super) fn use_of(&self, whose: Whose, serving: &Serving) -> ConnectorUse {
        let called = self.called.get(&whose).copied().unwrap_or_default();
        let mut used = ConnectorUse {
            calls_this_week: called.this_week,
            called_ms: called.last_ms,
            ..ConnectorUse::default()
        };
        if let Some(known) = self.known.get(&serving.key()) {
            if let Some(learned) = &known.learned {
                learned.tell(serving, &mut used);
            }
            known.tried.tell(&mut used);
        }
        used
    }
}

pub(super) fn of(settings: &Settings, whose: Whose) -> Option<Serving> {
    let serving = match whose {
        Whose::Connector(id) => Serving::connector(id, settings.connectors.get(&id)?),
        Whose::Extension(id) => Serving::service(settings, id)?,
    };
    serving.is_a_service().then_some(serving)
}

pub(super) fn everyone(settings: &Settings) -> impl Iterator<Item = Whose> {
    let connectors = settings.connectors.keys().map(|id| Whose::from(*id));
    let extensions = settings.extensions.iter();
    let extensions = extensions.filter(|(_, kept)| kept.service.is_some());
    let extensions = extensions.filter_map(|(id, _)| id.parse().map(Whose::Extension).ok());
    connectors.chain(extensions)
}

fn that_call_by_themselves(settings: &Settings) -> impl Iterator<Item = ExtensionId> {
    let extensions = settings.extensions.iter();
    let extensions = extensions.filter(|(_, kept)| {
        ours_in(&kept.manifest).is_ok_and(|its| its.settings_writes || !its.commands.is_empty())
    });
    extensions.filter_map(|(id, _)| id.parse().ok())
}

pub(super) fn has_calls(settings: &Settings, whose: Whose) -> bool {
    let calls_by_itself = whose
        .extension()
        .is_some_and(|id| that_call_by_themselves(settings).any(|its| its == id));
    calls_by_itself || of(settings, whose).is_some()
}

pub(super) fn is_on(settings: &Settings, whose: Whose) -> bool {
    let id = whose.extension();
    id.is_none_or(|id| settings.has_on(id.as_str()))
}

pub(super) fn described(view: &View, whose: Whose) -> Result<ConnectorTools> {
    let its = of(&view.index().state, whose).ok_or_else(was_removed)?;
    let learned = view.mine::<State>().services.learned(&its);
    let learned = learned.ok_or_else(|| GatewayError::Worker(NOBODY_LOOKED.into()))?;
    let (secrets, token) = secrets_of(view, &its).unwrap_or_default();
    let hidden = Hidden::new(secrets.values(), token.as_ref());
    let is = Described::new(&learned.tools, &learned.skills, &hidden).is;
    Ok(match whose {
        Whose::Connector(_) => is,
        Whose::Extension(_) => ConnectorTools {
            sum: learned.version(),
            ..is
        },
    })
}

pub(super) fn ends_whats_over(view: &View) {
    let settings = &view.index().state;
    let goes_on = everyone(settings).filter(|whose| {
        let its = of(settings, *whose);
        let is_let_in =
            its.is_some_and(|its| !its.signs_in() || sign_ins::of(view, *whose).is_some());
        is_let_in && is_on(settings, *whose)
    });
    let goes_on = goes_on.filter_map(|whose| Some(of(settings, whose)?.key()));
    let goes_on: BTreeSet<_> = goes_on.collect();
    let live = &view.mine::<State>().services.live;
    live.0.lock().unwrap().retain(|key, service| {
        let stays = goes_on.contains(key);
        if !stays {
            service.over.send_replace(true);
        }
        stays
    });
}

pub(super) fn unknown(view: &View) -> Vec<Whose> {
    let (index, services) = (view.index(), &view.mine::<State>().services);
    let held = |name: &str| sign_ins::to_lend(index, view.secrets(), name);
    let is_unknown = |whose: &Whose| {
        let its = of(&index.state, *whose);
        its.is_some_and(|its| !services.known.contains_key(&its.key()) && its.secrets(held).is_ok())
    };
    let all = everyone(&index.state).filter(|whose| is_on(&index.state, *whose));
    all.filter(is_unknown).collect()
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    let settings = step.settings();
    let all: Vec<_> = everyone(settings)
        .filter_map(|whose| of(settings, whose))
        .collect();
    let keys: BTreeSet<_> = all.iter().map(Serving::key).collect();
    let unread = step.unread();
    let ids = all.iter().filter_map(Serving::whose);
    let by_themselves = that_call_by_themselves(settings).map(Whose::Extension);
    let ids = ids.chain(by_themselves);
    let ids: BTreeSet<_> = ids.chain(unread.iter().copied()).collect();
    let is_there = move |key: &str| {
        let of_unread = whose_is(key).is_some_and(|whose| unread.contains(&whose));
        of_unread || keys.contains(key)
    };
    store::keep_services(step.tx(), &is_there)?;
    store::keep_calls_only_of(step.tx(), &ids).map_err(crate::gateway::StoreError::from)?;
    step.change(move |state: &mut State| {
        let Services { known, called, .. } = &mut state.services;
        known.retain(|key, _| is_there(key));
        called.retain(|id, _| ids.contains(id));
    });
    Ok(())
}

pub(super) fn counts_again(view: &mut View) -> Result<()> {
    let called = view.read(|db| Ok(store::counted(db, now_ms())?))?;
    view.mine_mut::<State>().services.called = called;
    Ok(())
}

fn knows(gateway: &Gateway, serving: &Serving, change: impl FnOnce(&mut Known)) {
    let key = serving.key();
    gateway.with(|core| {
        let before = {
            let view = core.view();
            let known = &view.mine::<State>().services.known;
            known.get(&key).cloned()
        };
        let mut now = before.clone().unwrap_or_default();
        change(&mut now);
        if before.as_ref() == Some(&now) {
            return;
        }
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let its = serving.whose().and_then(|id| of(step.settings(), id));
            if its.is_none_or(|its| its.key() != key) {
                return Ok(());
            }
            let has_learned = before.and_then(|it| it.learned) != now.learned;
            store::put_service(step.tx(), &key, &now, has_learned)?;
            step.change(move |state: &mut State| drop(state.services.known.insert(key, now)));
            Ok(())
        });
        if let Err(error) = saved {
            meh_telemetry::report!(error, "couldn't save how a connector did");
        }
        show_each(&mut core.view());
    });
}

fn serving_in(settings: &Settings, project: ProjectId) -> Vec<Serving> {
    let mut all = serving(settings, project, vec![], None);
    all.retain(Serving::is_a_service);
    all
}

type Finds<'a> = &'a (dyn Fn(&View) -> std::result::Result<Serving, String> + Send + Sync);

struct Reached<'a> {
    gateway: Gateway,
    finds: Finds<'a>,
    serving: Serving,
    secrets: Secrets,
    known: Known,
    service: Arc<Service>,
    through: Option<reqwest::Client>,
}

impl<'a> Reached<'a> {
    async fn with(gateway: &Gateway, finds: Finds<'a>) -> std::result::Result<Self, Refusal> {
        let serving = gateway.with(|core| finds(&core.view()))?;
        if let Some(whose) = serving.whose() {
            sign_ins::renew_if_over(gateway, whose).await;
        }
        gateway.with(|core| {
            let view = core.view();
            let serving = finds(&view)?;
            let secrets = secrets_of(&view, &serving)?;
            let services = &view.mine::<State>().services;
            let key = serving.key();
            let through = match serving.source {
                Source::Service { .. } => Some(sign_ins::guarded(&view).ok_or(NO_WAY_THERE)?),
                _ => None,
            };
            Ok(Self {
                through,
                gateway: gateway.clone(),
                finds,
                secrets,
                known: services.known.get(&key).cloned().unwrap_or_default(),
                service: services.live(&key),
                serving,
            })
        })
    }

    fn still_may(&self) -> std::result::Result<(), Refusal> {
        self.gateway.with(|core| {
            let view = core.view();
            let now = (self.finds)(&view)?;
            if now != self.serving {
                return Err(NOT_THERE.into());
            }
            Ok(secrets_of(&view, &now).map(drop)?)
        })
    }

    async fn client(&self) -> std::result::Result<Arc<Client>, Refusal> {
        let (secrets, token) = &self.secrets;
        let mut held = self.service.client.lock().await;
        if let Some((was, client)) = held.as_ref()
            && was == secrets
            && !client.is_closed()
        {
            client.use_token(token.clone());
            return Ok(client.clone());
        }
        *held = None;
        let McpServer::Http { url, .. } = &self.serving.server else {
            return Err(NOT_THERE.into());
        };
        let place = Place::Web(Address {
            url: url.clone(),
            secrets: secrets.clone(),
            token: token.clone(),
            settings: self.serving.settings(),
            room: Some(self.service.room.clone()),
            through: self.through.clone(),
        });
        let era = self.known.spoke.as_ref().and_then(Spoke::still);
        let client = Client::connect(&place, self.hidden(), era).await;
        let client = Arc::new(self.heard(client)?);
        if era != Some(client.era()) {
            let spoke = Spoke::now(client.era());
            knows(&self.gateway, &self.serving, |its| its.spoke = Some(spoke));
        }
        *held = Some((secrets.clone(), client.clone()));
        Ok(client)
    }

    fn hidden(&self) -> Hidden {
        let (secrets, token) = &self.secrets;
        Hidden::new(secrets.values(), token.as_ref())
    }

    fn heard<T>(&self, answer: std::result::Result<T, Refusal>) -> std::result::Result<T, Refusal> {
        let works = match &answer {
            Ok(_) => Some(true),
            Err(why) => why.cause.says_it_works(),
        };
        if let Some(works) = works {
            knows(&self.gateway, &self.serving, |its| match &answer {
                Err(why) if !works => its.tried.failed(now_ms(), why),
                _ => its.tried.worked(now_ms()),
            });
        }
        if let (Some(true), Some(id)) = (works, self.serving.whose()) {
            self.gateway.with(|core| could_try(&mut core.view(), id));
        }
        answer
    }

    async fn request(&self, method: &str, params: Value) -> Answer {
        let client = self.client().await?;
        self.still_may()?;
        let first = client.request(method, params.clone()).await;
        if !first.as_ref().is_err_and(|why| why.wants_a_new_greeting) {
            return self.heard(first);
        }
        let client = self.client().await?;
        self.still_may()?;
        self.heard(client.request(method, params).await)
    }

    async fn call(&self, thread: ThreadId, params: Value) -> Answer {
        let whose = self.serving.whose();
        let keeps = |did: &Did| {
            let did = did.clone();
            if let Some(whose) = whose {
                called(&self.gateway, whose, |db| {
                    connector_calls::put(db, whose, &Call { thread, did })
                });
            }
        };
        let calling = Calling::begins(&params, self.hidden(), keeps);
        let answer = self.request("tools/call", params).await;
        calling.ends(&answer);
        answer
    }

    async fn look(&self, is_wanted: impl Fn(Option<&Learned>) -> bool) -> LookedUp {
        let _one_at_a_time = self.service.looking.lock().await;
        let key = self.serving.key();
        let known = self.gateway.with(|core| {
            let view = core.view();
            let known = &view.mine::<State>().services.known;
            known.get(&key).and_then(|its| its.learned.clone())
        });
        if let Some(known) = known.filter(|known| !is_wanted(Some(known))) {
            return Ok(known);
        }
        let lists = async {
            let client = self.client().await?;
            let listed = client.list_tools().await;
            Ok((client, self.heard(listed)?))
        };
        let took_too_long = |_| self.heard(Err(Refusal::took_too_long(String::new())));
        let (client, listed) = timeout(LONGEST_LOOK, lists)
            .await
            .unwrap_or_else(took_too_long)?;
        Ok(self.learns(client.hello(), listed))
    }

    fn learns(&self, hello: &Value, listed: Listed) -> Arc<Learned> {
        let before = self.known.learned.as_deref();
        let learned = Arc::new(Learned::new(&self.serving, hello, listed, before));
        let described = Described::new(&learned.tools, &learned.skills, &self.hidden()).is;
        let mark = self.serving.server.mark();
        let saved = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                match self.serving.source {
                    Source::Connector(id) => tools_described(step, id, mark, &described),
                    Source::Service { id, .. } => {
                        super::skills::learn(step, id.into(), &described.skills)
                    }
                    Source::Extension { .. } => Ok(()),
                }
            })
        });
        if let Err(error) = saved {
            tracing::warn!("exception.message" = %error, "couldn't keep what a connector's tools do");
        }
        knows(&self.gateway, &self.serving, |its| {
            its.learned = Some(learned.clone());
            its.tried = Tried::listed(now_ms());
        });
        learned
    }

    fn looks_again_if_new(&self, entry: &Value) {
        let listed = self.known.learned.iter().flat_map(|its| &its.skills);
        let now = skills::Served::read(entry.clone()).ok();
        let is_known = now.is_some_and(|now| listed.clone().any(|its| *its == now));
        if let (false, Some(whose)) = (is_known, self.serving.whose()) {
            self.gateway
                .with(|core| trying::looks_later(&mut core.view(), whose));
        }
    }

    async fn learned(&self) -> LookedUp {
        let known = self.known.learned.clone();
        let is_old = |its: Option<&Learned>| its.is_none_or(Learned::is_old);
        if let Some(known) = known.clone().filter(|its| !is_old(Some(its))) {
            return Ok(known);
        }
        let Some(known) = known else {
            return self.look(is_old).await;
        };
        match timeout(LOOKING_AGAIN, self.look(is_old)).await {
            Ok(looked) => Ok(looked.unwrap_or(known)),
            Err(_) => {
                if let Some(whose) = self.serving.whose() {
                    self.gateway
                        .with(|core| trying::looks_later(&mut core.view(), whose));
                }
                Ok(known)
            }
        }
    }
}

fn secrets_of(view: &View, serving: &Serving) -> std::result::Result<Secrets, String> {
    serving.secrets(|name| sign_ins::to_lend(view.index(), view.secrets(), name))
}

type LookedUp = std::result::Result<Arc<Learned>, Refusal>;

pub(super) fn called(
    gateway: &Gateway,
    whose: Whose,
    puts: impl FnOnce(&Tx) -> rusqlite::Result<()>,
) {
    gateway.with(|core| {
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let is_there = has_calls(step.settings(), whose);
            let kept = is_there.then(|| puts(step.tx()));
            Ok(kept.transpose().map_err(crate::gateway::StoreError::from)?)
        });
        let mut view = core.view();
        if let Err(error) = saved.and_then(|_| counts_again(&mut view)) {
            meh_telemetry::report!(error, "couldn't save a call of a connector");
        }
        show_each(&mut view);
    });
}

fn finds_for_itself(view: &View, whose: Whose) -> std::result::Result<Serving, String> {
    let settings = &view.index().state;
    let its = of(settings, whose).ok_or_else(|| was_removed().to_string())?;
    match is_on(settings, whose) {
        true => Ok(its),
        false => Err(IS_OFF.to_owned()),
    }
}

pub(super) async fn file_of_a_skill(
    gateway: &Gateway,
    whose: Whose,
    uri: &str,
    sum: &str,
    path: &str,
) -> Result<String> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let reads = async {
        let reached = Reached::with(gateway, &finds).await?;
        let known = reached.learned().await?;
        let its = known.skills.iter().find(|its| its.uri == uri);
        let its = its.filter(|its| its.sum().as_deref() == Some(sum));
        let its = its.ok_or("its connector lists another one now. Look at it again")?;
        let file = json!({"uri": its.file(path)?.uri});
        let answer = reached.request("resources/read", file).await?;
        match its.file_from(path, &answer) {
            Ok(content) => Ok(reached.hidden().out_of(&as_text(content)?)),
            Err(why) => {
                reached.look(|_| true).await?;
                Err(format!("{why}. Look at it again").into())
            }
        }
    };
    let read = timeout(LONGEST_LOOK, unless_its_over(gateway, &finds, reads)).await;
    let read = read.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())));
    read.map_err(|why| GatewayError::Worker(why.message.into()))
}

pub(super) async fn look_again(gateway: &Gateway, whose: Whose) -> Result<()> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let looks = async { Reached::with(gateway, &finds).await?.look(|_| true).await };
    let looked = unless_its_over(gateway, &finds, looks).await;
    looked
        .map(drop)
        .map_err(|why| GatewayError::Worker(why.message.into()))
}

pub(super) fn runs_there(
    view: &View,
    worker: DeviceId,
    thread: ThreadId,
) -> std::result::Result<ProjectId, String> {
    view.still_works().map_err(|error| error.to_string())?;
    let index = view.index();
    let listed = index.threads.get(&thread);
    let listed = listed.filter(|listed| listed.worker == worker);
    let project = listed.ok_or("this device doesn't run that thread")?.project;
    place::runs(index, worker, project)?;
    Ok(project)
}

fn finds(
    view: &View,
    worker: DeviceId,
    asked: &AskConnector,
) -> std::result::Result<Serving, String> {
    let project = runs_there(view, worker, asked.thread)?;
    let index = view.index();
    let all = serving_in(&index.state, project).into_iter();
    let mut all = all.chain(services(&index.state));
    let found = all.find(|serving| serving.leads() == asked.connector);
    found.ok_or_else(|| NOT_THERE.to_owned())
}

pub(super) async fn until_its_listed(gateway: &Gateway, thread: ThreadId) {
    let is_listed = || gateway.with(|core| core.view().index().threads.contains_key(&thread));
    if is_listed() {
        return;
    }
    let mut news = gateway.with(|core| core.view().hear());
    let comes = async { while !is_listed() && !matches!(news.recv().await, Err(Closed)) {} };
    let _ = timeout(LISTED_WITHIN, comes).await;
}

pub async fn ask(
    gateway: &Gateway,
    worker: DeviceId,
    asked: AskConnector,
    method: &str,
    params: Value,
) -> Answer {
    mcp::check(&params)?;
    until_its_listed(gateway, asked.thread).await;
    let finds = |view: &View| finds(view, worker, &asked);
    unless_its_over(
        gateway,
        &finds,
        answers(gateway, &finds, asked.thread, method, params),
    )
    .await
}

fn live(gateway: &Gateway, finds: Finds) -> std::result::Result<Arc<Service>, String> {
    gateway.with(|core| {
        let view = core.view();
        let key = finds(&view)?.key();
        Ok(view.mine::<State>().services.live(&key))
    })
}

async fn unless_its_over<T>(
    gateway: &Gateway,
    finds: Finds<'_>,
    does: impl Future<Output = std::result::Result<T, Refusal>>,
) -> std::result::Result<T, Refusal> {
    let mut over = live(gateway, finds)?.over.subscribe();
    let is_over = async {
        let _ = over.wait_for(|is_over| *is_over).await;
        let why = gateway.with(|core| {
            let view = core.view();
            finds(&view).and_then(|its| secrets_of(&view, &its).map(drop))
        });
        Err(why.err().unwrap_or_else(|| NOT_THERE.to_owned()).into())
    };
    tokio::select! {
        biased;
        over = is_over => over,
        did = does => did,
    }
}

async fn answers(
    gateway: &Gateway,
    finds: Finds<'_>,
    thread: ThreadId,
    method: &str,
    params: Value,
) -> Answer {
    let is_a_call = method == "tools/call";
    let service = live(gateway, finds)?;
    let _one_of_its_share = match is_a_call || mcp::is_passed_on(method) {
        true => Some(service.calls.acquire().await),
        false => None,
    };
    let reached = Reached::with(gateway, finds).await?;
    match method {
        "initialize" => Ok(reached.learned().await?.hello.clone()),
        "tools/list" => Ok(json!({"tools": reached.learned().await?.tools})),
        skills::LIST => Ok(json!({"skills": reached.learned().await?.skills})),
        "tools/call" => reached.call(thread, params).await,
        skills::GET => {
            let answer = reached.request(method, params).await?;
            reached.looks_again_if_new(&answer["skill"]);
            Ok(answer)
        }
        method if mcp::is_passed_on(method) => reached.request(method, params).await,
        _ => Err(Refusal {
            code: rpc::NO_METHOD,
            ..Refusal::from(format!("meh doesn't support {method}"))
        }),
    }
}

pub fn serve(
    gateway: Gateway,
    worker: DeviceId,
    mut until_out: watch::Receiver<()>,
    asked: AskConnector,
    mut message: Value,
) -> Response {
    let answers = async move {
        let is_out = async {
            let _ = until_out.changed().await;
            Err(gateway.why_its_out(worker).to_string().into())
        };
        let method = message["method"].as_str().unwrap_or_default().to_owned();
        let asks = ask(&gateway, worker, asked, &method, message["params"].take());
        let answer = tokio::select! {
            biased;
            answer = is_out => answer,
            answer = asks => answer,
        };
        let mut reply = json!({"jsonrpc": "2.0", "id": message["id"]});
        match answer {
            Ok(result) => reply["result"] = result,
            Err(why) => reply["error"] = why.to_send(),
        }
        json(&reply)
    };
    once(answers.in_current_span())
}
