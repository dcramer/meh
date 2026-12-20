#[cfg(test)]
pub mod tests;

use super::{
    State, sign_ins,
    state::{could_try, show_each},
    store, tools_described, trying, was_removed,
};
use crate::{
    connectors::{
        Learned, Secrets, Serving, Source, Spoke, calling::Calling, described::Described, serving,
        tried::Tried,
    },
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::{Tx, db::json},
        shared::api::once,
    },
    mcp::{self, Address, Answer, Client, Hidden, Listed, Place, Refusal, Room},
    now_ms, rpc,
    store::connector_calls::{self, Called},
};
use axum::response::Response;
use meh_link::{
    api::{ConnectorUse, calls::Call, mcp::AskConnector},
    place,
    shared::{McpServer, State as Settings},
};
use meh_proto::id::{ConnectorId, DeviceId, ProjectId, ThreadId};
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
const NOT_THERE: &str = "it was removed or changed since this agent started";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Services {
    known: BTreeMap<String, Known>,
    called: BTreeMap<ConnectorId, Called>,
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
    calls: Semaphore,
    room: Room,
    client: tokio::sync::Mutex<Option<Connected>>,
    looking: tokio::sync::Mutex<()>,
}

impl Default for Service {
    fn default() -> Self {
        Self {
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
            called: connector_calls::counted(tx, now_ms())
                .map_err(crate::gateway::StoreError::from)?,
            live: Live::default(),
        })
    }

    fn live(&self, key: &str) -> Arc<Service> {
        let mut all = self.live.0.lock().unwrap();
        all.entry(key.to_owned()).or_default().clone()
    }

    pub(super) fn use_of(&self, id: ConnectorId, serving: &Serving) -> ConnectorUse {
        let called = self.called.get(&id).copied().unwrap_or_default();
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

pub(super) fn of(settings: &Settings, id: ConnectorId) -> Option<Serving> {
    let serving = Serving::connector(id, settings.connectors.get(&id)?);
    serving.is_a_service().then_some(serving)
}

pub(super) fn unknown(view: &View) -> Vec<ConnectorId> {
    let (index, services) = (view.index(), &view.mine::<State>().services);
    let held = |name: &str| sign_ins::to_lend(index, view.secrets(), name);
    let is_unknown = |id: &ConnectorId| {
        let its = of(&index.state, *id);
        its.is_some_and(|its| !services.known.contains_key(&its.key()) && its.secrets(held).is_ok())
    };
    let all = index.state.connectors.keys().copied();
    all.filter(is_unknown).collect()
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    let settings = step.settings();
    let connectors = settings.connectors.keys();
    let connectors: Vec<_> = connectors.filter_map(|id| of(settings, *id)).collect();
    let projects = settings.projects.keys();
    let own = projects.flat_map(|project| serving(settings, *project, vec![], None));
    let own: Vec<_> = own.filter(Serving::is_a_service).collect();
    let keys: BTreeSet<_> = connectors.iter().chain(&own).map(Serving::key).collect();
    let ids: BTreeSet<_> = connectors
        .iter()
        .filter_map(Serving::connector_id)
        .collect();
    let known = &step.mine::<State>().services.known;
    for key in known.keys().filter(|key| !keys.contains(*key)) {
        store::forget_service(step.tx(), key)?;
    }
    connector_calls::keep_only(step.tx(), &ids).map_err(crate::gateway::StoreError::from)?;
    step.change(move |state: &mut State| {
        let Services {
            known,
            called,
            live,
        } = &mut state.services;
        known.retain(|key, _| keys.contains(key));
        called.retain(|id, _| ids.contains(id));
        live.0.lock().unwrap().retain(|key, _| keys.contains(key));
    });
    Ok(())
}

pub(super) fn counts_again(view: &mut View) -> Result<()> {
    let called = view.read(|db| Ok(connector_calls::counted(db, now_ms())?))?;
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
            let is_there = |its: &Serving| its.key() == key;
            let is_there = match serving.source {
                Source::Connector(id) => of(step.settings(), id).is_some_and(|it| is_there(&it)),
                Source::Project(id) => serving_in(step.settings(), id).iter().any(is_there),
                Source::Extension { .. } => false,
            };
            if !is_there {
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
}

impl<'a> Reached<'a> {
    async fn with(gateway: &Gateway, finds: Finds<'a>) -> std::result::Result<Self, Refusal> {
        let serving = gateway.with(|core| finds(&core.view()))?;
        if let Source::Connector(id) = serving.source {
            sign_ins::renew_if_over(gateway, id).await;
        }
        gateway.with(|core| {
            let view = core.view();
            let serving = finds(&view)?;
            let secrets = secrets_of(&view, &serving)?;
            let services = &view.mine::<State>().services;
            let key = serving.key();
            Ok(Self {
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
        if let (Some(true), Some(id)) = (works, self.serving.connector_id()) {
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
        let connector = self.serving.connector_id();
        let keeps = |call: &Call| {
            if let Some(connector) = connector {
                called(&self.gateway, connector, call);
            }
        };
        let calling = Calling::begins(thread, &params, self.hidden(), keeps);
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
        if let Source::Connector(id) = self.serving.source {
            let described = Described::new(&listed.tools, &self.hidden());
            let mark = self.serving.server.mark();
            let saved = self.gateway.with(|core| {
                core.save(While::ItsTheGateway, Keep::Soon, |step| {
                    tools_described(step, id, mark, &described.is)
                })
            });
            if let Err(error) = saved {
                tracing::warn!("exception.message" = %error, "couldn't keep what a connector's tools do");
            }
        }
        let learned = Arc::new(Learned::new(&self.serving, hello, listed));
        knows(&self.gateway, &self.serving, |its| {
            its.learned = Some(learned.clone());
            its.tried = Tried::listed(now_ms());
        });
        learned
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
                if let Source::Connector(id) = self.serving.source {
                    self.gateway
                        .with(|core| trying::looks_later(&mut core.view(), id));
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

fn called(gateway: &Gateway, connector: ConnectorId, call: &Call) {
    gateway.with(|core| {
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let is_there = of(step.settings(), connector).is_some();
            let kept = is_there.then(|| connector_calls::put(step.tx(), connector, call));
            Ok(kept.transpose().map_err(crate::gateway::StoreError::from)?)
        });
        let mut view = core.view();
        if let Err(error) = saved.and_then(|_| counts_again(&mut view)) {
            meh_telemetry::report!(error, "couldn't save a call of a connector");
        }
        show_each(&mut view);
    });
}

pub(super) async fn look_again(gateway: &Gateway, connector: ConnectorId) -> Result<()> {
    let finds = |view: &View| {
        let its = of(&view.index().state, connector);
        its.ok_or_else(|| was_removed().to_string())
    };
    let looked = async { Reached::with(gateway, &finds).await?.look(|_| true).await };
    let looked = looked.await;
    looked
        .map(drop)
        .map_err(|why| GatewayError::Worker(why.message.into()))
}

fn finds(
    view: &View,
    worker: DeviceId,
    asked: &AskConnector,
) -> std::result::Result<Serving, String> {
    view.still_works().map_err(|error| error.to_string())?;
    let index = view.index();
    let listed = index.threads.get(&asked.thread);
    let listed = listed.filter(|listed| listed.worker == worker);
    let project = listed.ok_or("this device doesn't run that thread")?.project;
    place::runs(index, worker, project)?;
    let mut all = serving_in(&index.state, project).into_iter();
    let found = all.find(|serving| serving.leads() == asked.connector);
    found.ok_or_else(|| NOT_THERE.to_owned())
}

async fn until_its_listed(gateway: &Gateway, thread: ThreadId) {
    let is_listed = || gateway.with(|core| core.view().index().threads.contains_key(&thread));
    if is_listed() {
        return;
    }
    let (_, mut news) = gateway.with(|core| core.view().follow());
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
    let is_a_call = method == "tools/call";
    let service = gateway.with(|core| {
        let view = core.view();
        let key = finds(&view)?.key();
        Ok::<_, String>(view.mine::<State>().services.live(&key))
    })?;
    let _one_of_its_share = match is_a_call || mcp::is_passed_on(method) {
        true => Some(service.calls.acquire().await),
        false => None,
    };
    let reached = Reached::with(gateway, &finds).await?;
    match method {
        "initialize" => Ok(reached.learned().await?.hello.clone()),
        "tools/list" => Ok(json!({"tools": reached.learned().await?.tools})),
        "tools/call" => reached.call(asked.thread, params).await,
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
