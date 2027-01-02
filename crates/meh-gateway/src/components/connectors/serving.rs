#[cfg(test)]
pub mod tests;

use super::{
    State,
    connecting::{connect, with_what_to_do},
    conversation, probe,
    state::{could_try, show_each},
    store, tools_described, was_removed, whose_is,
};
use crate::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    base::Tx,
    now_ms, rpc,
    shared::sign_ins::{self, SignedIn},
};
use meh_daemon_common::{
    mcp::{
        self, Address, Answer, Cause, Client, Hidden, Listed, Place, Refusal, Room,
        events::{
            self, EventDescriptor, Lease, PollRequest, PollResult, SubscribeRequest,
            UnsubscribeRequest,
        },
        skills::{self, NotWhole},
    },
    mcp_servers::{
        CachedEra, ConnectionStatus, ServerCapabilities, ServerConfig, ServerSecrets, ServerSource,
        ToolSummaries, servers_for, services_for,
    },
    packs::copy::Copy,
};
use meh_link::{
    api::{
        ConnectorUse,
        gateway_rpc::{CancelElicitation, Elicit},
        mcp::AskConnector,
        tools::ConnectorTools,
    },
    placement,
    scoped_http::ScopedHttpClient,
    shared::{McpServer, State as Settings, ToolOwner},
};
use meh_proto::{
    extension::ExtensionId,
    id::{ConnectorId, DeviceId, ThreadId},
    thread::ThreadTarget,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Semaphore, broadcast::error::RecvError::Closed, watch},
    time::timeout,
};

const CALLS_AT_ONCE: usize = 32;
pub(super) const BYTES_AT_ONCE: usize = 64 * 1024 * 1024;
const LOOKED_UP_WITHIN: Duration = Duration::from_secs(30);
const POLLED_WITHIN: Duration = Duration::from_secs(20);
const SUBSCRIBED_WITHIN: Duration = Duration::from_secs(40);
const UNSUBSCRIBED_WITHIN: Duration = Duration::from_secs(10);
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);
const MOST_LOOKS: usize = 2;
const LOOKING_AGAIN: Duration = Duration::from_secs(5);
const ELICIT_WITHIN: Duration = Duration::from_secs(60 * 60);
const RESOURCE_READ_WITHIN: Duration = Duration::from_secs(10);
const LISTED_WITHIN: Duration = Duration::from_secs(10);
const ANOTHER_SIGN_IN: &str = "someone signed in to it again. Try again";
pub(super) const NOBODY_LOOKED: &str = "its tools haven't been checked yet";
const ANOTHER_VERSION: &str = "its connector has a different version now";
const NOT_SAID: &str = "its connector didn't confirm that it still has that skill";
const NOT_THERE: &str = "it was removed or changed since this agent started";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Services {
    known: BTreeMap<String, Known>,
    live: Live,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Known {
    pub(super) learned: Option<Arc<ServerCapabilities>>,
    pub(super) tried: ConnectionStatus,
    pub(super) spoke: Option<CachedEra>,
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

pub(super) struct Connected {
    secrets: BTreeMap<String, String>,
    sign_in: Option<SignedIn>,
    client: Arc<Client>,
}

pub(super) struct EndsIfLeft(Option<Connected>);

impl EndsIfLeft {
    pub(super) fn without_an_account(client: Arc<Client>) -> Self {
        Self(Some(Connected {
            secrets: BTreeMap::new(),
            sign_in: None,
            client,
        }))
    }
}

impl Drop for EndsIfLeft {
    fn drop(&mut self) {
        if let Some(left) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move { left.client.end().await });
        }
    }
}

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
            live: Live::default(),
        })
    }

    pub(super) fn learned(&self, serving: &ServerConfig) -> Option<Arc<ServerCapabilities>> {
        self.known.get(&serving.key())?.learned.clone()
    }

    fn live(&self, key: &str) -> Arc<Service> {
        let mut all = self.live.0.lock().unwrap();
        all.entry(key.to_owned()).or_default().clone()
    }

    pub(super) fn use_of(&self, serving: &ServerConfig) -> ConnectorUse {
        let mut used = ConnectorUse::default();
        if let Some(known) = self.known.get(&serving.key()) {
            if let Some(learned) = &known.learned {
                learned.fill_use(serving, &mut used);
            }
            known.tried.fill_use(&mut used);
        }
        used
    }
}

pub(super) fn of(settings: &Settings, whose: ToolOwner) -> Option<ServerConfig> {
    let serving = match whose {
        ToolOwner::Connector(id) => ServerConfig::from_connector(id, settings.connectors.get(&id)?),
        ToolOwner::Extension(id) => ServerConfig::from_service(settings, id)?,
    };
    serving.runs_through_gateway().then_some(serving)
}

pub(super) fn everyone(settings: &Settings) -> impl Iterator<Item = ToolOwner> {
    let connectors = settings.connectors.keys().map(|id| ToolOwner::from(*id));
    let extensions = settings.extensions.iter();
    let extensions = extensions.filter(|(_, kept)| kept.service.is_some());
    let extensions = extensions.filter_map(|(id, _)| id.parse().map(ToolOwner::Extension).ok());
    connectors.chain(extensions)
}

pub(super) fn is_on(settings: &Settings, whose: ToolOwner) -> bool {
    let id = whose.extension();
    id.is_none_or(|id| settings.has_on(id.as_str()))
}

pub(super) fn described(view: &View, whose: ToolOwner) -> Result<ConnectorTools> {
    let its = of(&view.index().state, whose).ok_or_else(was_removed)?;
    let learned = view.mine::<State>().services.learned(&its);
    let learned = learned.ok_or_else(|| GatewayError::Worker(NOBODY_LOOKED.into()))?;
    let is = ToolSummaries::of(&learned, &hidden(view, whose)).tools;
    Ok(match whose {
        ToolOwner::Connector(_) => is,
        ToolOwner::Extension(_) => ConnectorTools {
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

pub(super) fn can_be_asked(view: &View, whose: ToolOwner) -> bool {
    of(&view.index().state, whose).is_none_or(|its| secrets_of(view, &its).is_ok())
}

fn needs_a_sign_in(settings: &Settings, whose: ToolOwner) -> bool {
    settings.signs_in(whose) || of(settings, whose).is_some_and(|its| its.signs_in())
}

pub(super) fn gives_skills(view: &View, whose: ToolOwner) -> bool {
    let settings = &view.index().state;
    let can_be_reached = match needs_a_sign_in(settings, whose) {
        true => sign_ins::lasts(view, whose),
        false => can_be_asked(view, whose),
    };
    is_on(settings, whose) && can_be_reached
}

pub(super) fn hidden(view: &View, whose: ToolOwner) -> Hidden {
    let its = of(&view.index().state, whose);
    let lent = || super::probe::lent(view, whose.connector()?).ok();
    let secrets = match its {
        Some(its) => secrets_of(view, &its).ok(),
        None => lent().map(|lent| (lent.0, None)),
    };
    let (secrets, token) = secrets.unwrap_or_default();
    Hidden::new(secrets.values(), token.as_ref())
}

pub(super) fn unknown(view: &View) -> Vec<ToolOwner> {
    let (index, services) = (view.index(), &view.mine::<State>().services);
    let is_unknown = |whose: &ToolOwner| {
        let its = of(&index.state, *whose);
        its.is_some_and(|its| !services.known.contains_key(&its.key()))
            && can_be_asked(view, *whose)
    };
    let all = everyone(&index.state).filter(|whose| is_on(&index.state, *whose));
    all.filter(is_unknown).collect()
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    let settings = step.settings();
    let keys = everyone(settings).filter_map(|whose| Some(of(settings, whose)?.key()));
    let keys: BTreeSet<_> = keys.collect();
    let unread = step.unread();
    let is_there = move |key: &str| {
        let of_unread = whose_is(key).is_some_and(|whose| unread.contains(&whose));
        of_unread || keys.contains(key)
    };
    store::keep_services(step.tx(), &is_there)?;
    step.change(move |state: &mut State| {
        state.services.known.retain(|key, _| is_there(key));
    });
    Ok(())
}

pub(super) fn turned_away(view: &View) -> Vec<ToolOwner> {
    let settings = &view.index().state;
    let known = &view.mine::<State>().services.known;
    let connectors = settings.connectors.keys().map(|id| ToolOwner::from(*id));
    let was_refused = connectors.filter(|whose| {
        let its = of(settings, *whose).filter(|its| sign_ins::may_want_one(&its.server));
        its.is_some_and(|its| {
            known
                .get(&its.key())
                .is_some_and(|it| it.tried.was_refused())
        })
    });
    was_refused.collect()
}

async fn finds_its_sign_in(gateway: &Gateway, id: ConnectorId) {
    let server_of = |settings: &Settings| Some(settings.connectors.get(&id)?.server.clone());
    let Some(was) = gateway.with(|core| server_of(&core.view().index().state)) else {
        return;
    };
    let (is, network) = sign_ins::with_its_sign_in(gateway, Some(id.into()), was.clone()).await;
    if let McpServer::Http { url, .. } = &was {
        sign_ins::has_learned_network(gateway, id.into(), url, network);
    }
    if is == was {
        return;
    }
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|settings| {
                let its = settings.connectors.get_mut(&id);
                if let Some(its) = its.filter(|its| its.server == was) {
                    its.server = is;
                }
                Ok(())
            })
        })
    });
    if let Err(error) = saved {
        meh_telemetry::report!(error, "couldn't save that a connector wants a sign-in");
    }
}

fn knows(gateway: &Gateway, serving: &ServerConfig, change: impl FnOnce(&mut Known)) {
    gateway.with(|core| {
        let before = {
            let view = core.view();
            let known = &view.mine::<State>().services.known;
            known.get(&serving.key()).cloned()
        };
        let mut now = before.clone().unwrap_or_default();
        change(&mut now);
        if before.as_ref() == Some(&now) {
            return;
        }
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            now_known(step, serving, now)
        });
        if let Err(error) = saved {
            meh_telemetry::report!(error, "couldn't save how a connector did");
        }
        show_each(&mut core.view());
    });
}

pub(super) fn now_known(step: &mut Step, serving: &ServerConfig, now: Known) -> Result<()> {
    let key = serving.key();
    let its = serving.whose().and_then(|id| of(step.settings(), id));
    if its.is_none_or(|its| its.key() != key) {
        return Ok(());
    }
    let before = step.mine::<State>().services.known.get(&key);
    let has_learned = before.and_then(|it| it.learned.as_ref()) != now.learned.as_ref();
    store::put_service(step.tx(), &key, &now, has_learned)?;
    step.change(move |state: &mut State| drop(state.services.known.insert(key, now)));
    Ok(())
}

fn serving_in(settings: &Settings, target: ThreadTarget) -> Vec<ServerConfig> {
    let mut all = servers_for(settings, target, vec![], None);
    all.retain(ServerConfig::runs_through_gateway);
    all
}

fn all_in(settings: &Settings, target: ThreadTarget) -> impl Iterator<Item = ServerConfig> {
    let mut all = serving_in(settings, target);
    for service in services_for(settings, target) {
        if !all.contains(&service) {
            all.push(service);
        }
    }
    all.into_iter()
}

type Finds<'a> = &'a (dyn Fn(&View) -> std::result::Result<ServerConfig, String> + Send + Sync);

struct Reached<'a> {
    gateway: Gateway,
    finds: Finds<'a>,
    serving: ServerConfig,
    secrets: ServerSecrets,
    known: Known,
    service: Arc<Service>,
    through: Option<ScopedHttpClient>,
}

impl<'a> Reached<'a> {
    async fn with(gateway: &Gateway, finds: Finds<'a>) -> std::result::Result<Self, Refusal> {
        let serving = gateway.with(|core| finds(&core.view()))?;
        if let Some(whose) = serving.whose() {
            sign_ins::until_renewed(gateway, whose).await;
        }
        gateway.with(|core| {
            let view = core.view();
            let serving = finds(&view)?;
            let secrets = secrets_of(&view, &serving).map_err(|why| {
                let renewing = serving.whose().filter(|_| serving.is_sign_in_error(&why));
                let problem = renewing.and_then(|whose| sign_ins::why_not_renewed(&view, whose));
                problem.map_or(why, Refusal::from)
            })?;
            let services = &view.mine::<State>().services;
            let key = serving.key();
            let through = match serving.source {
                ServerSource::Service { .. } => Some(sign_ins::guarded(&view)?),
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
            secrets_of(&view, &now).map(drop)
        })
    }

    async fn client(&self) -> std::result::Result<Arc<Client>, Refusal> {
        let mut held = self.service.client.lock().await;
        let (secrets, sign_in) = self.lets_in()?;
        if let Some(was) = held.as_ref()
            && was.secrets == secrets.0
            && was.sign_in == sign_in
            && !was.client.is_closed()
        {
            was.client.use_token(secrets.1);
            return Ok(was.client.clone());
        }
        *held = None;
        let connected = self.greets(secrets, sign_in).await?;
        Ok(held.insert(connected).client.clone())
    }

    fn keeps_unless_one_has_a_session(&self, looked_with: &mut EndsIfLeft) {
        if let Ok(mut held) = self.service.client.try_lock() {
            let has_a_session = |held: &Connected| held.client.has_a_session();
            if !held.as_ref().is_some_and(has_a_session) {
                *held = looked_with.0.take();
            }
        }
    }

    fn lets_in(&self) -> std::result::Result<(ServerSecrets, Option<SignedIn>), Refusal> {
        let whose = self.serving.whose().filter(|_| self.serving.signs_in());
        self.gateway.with(|core| {
            let view = core.view();
            if !(self.finds)(&view)?.is_at_the_address_of(&self.serving) {
                return Err(NOT_THERE.into());
            }
            let sign_in = whose.and_then(|whose| sign_ins::signed_in(view.secrets(), whose));
            Ok((secrets_of(&view, &self.serving)?, sign_in))
        })
    }

    async fn greets(
        &self,
        (secrets, token): ServerSecrets,
        sign_in: Option<SignedIn>,
    ) -> std::result::Result<Connected, Refusal> {
        let whose = self.serving.whose().filter(|_| self.serving.signs_in());
        let hears = whose.and_then(|whose| {
            self.gateway
                .with(|core| sign_ins::hears(&core.view(), whose))
        });
        let McpServer::Http { url, .. } = &self.serving.server else {
            return Err(NOT_THERE.into());
        };
        let hidden = Hidden::new(secrets.values(), token.as_ref());
        let address = Address {
            url: url.clone(),
            secrets: secrets.clone(),
            token,
            hears,
            settings: self.serving.settings(),
            room: Some(self.service.room.clone()),
            through: self.through.clone(),
        };
        let era = self.known.spoke.as_ref().and_then(CachedEra::current);
        let client = match &self.serving.source {
            ServerSource::Connector(id) => {
                connect(&self.gateway, (*id).into(), address, hidden, era).await
            }
            _ => Client::connect(&Place::Web(address), hidden, era).await,
        };
        let client = Arc::new(self.heard(client)?);
        let now = whose.and_then(|whose| {
            self.gateway
                .with(|core| sign_ins::signed_in(core.view().secrets(), whose))
        });
        if now != sign_in {
            return Err(ANOTHER_SIGN_IN.into());
        }
        if era != Some(client.era()) {
            let spoke = CachedEra::now(client.era());
            knows(&self.gateway, &self.serving, |its| its.spoke = Some(spoke));
        }
        Ok(Connected {
            secrets,
            sign_in,
            client,
        })
    }

    fn is_let_in(&self) {
        let whose = self.serving.whose().filter(|_| self.serving.signs_in());
        if let (Some(whose), (_, Some(token))) = (whose, &self.secrets) {
            sign_ins::answered(&self.gateway, whose, &token.value, reqwest::StatusCode::OK);
        }
    }

    fn hidden(&self) -> Hidden {
        let (secrets, token) = &self.secrets;
        Hidden::new(secrets.values(), token.as_ref())
    }

    fn heard<T>(&self, answer: std::result::Result<T, Refusal>) -> std::result::Result<T, Refusal> {
        let works = match &answer {
            Ok(_) => Some(true),
            Err(why) if self.serving.is_sign_in_error(why) => None,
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
        match self.serving.source {
            ServerSource::Connector(_) => answer.map_err(with_what_to_do),
            _ => answer,
        }
    }

    async fn request(&self, method: &str, params: Value, elicitation: mcp::Elicitation) -> Answer {
        let client = self.client().await?;
        self.still_may()?;
        let first = client
            .request_with(method, params.clone(), elicitation.clone())
            .await;
        if !first.as_ref().is_err_and(|why| why.wants_a_new_greeting) {
            return self.heard(first);
        }
        let client = self.client().await?;
        self.still_may()?;
        self.heard(client.request_with(method, params, elicitation).await)
    }

    fn addresses(&self, also: Option<&str>) -> BTreeSet<String> {
        let Some(whose) = self.serving.whose() else {
            return BTreeSet::new();
        };
        let known = self
            .gateway
            .with(|core| super::skills::addresses(&core.view(), whose));
        known.into_iter().chain(also.map(str::to_owned)).collect()
    }

    async fn look(
        &self,
        is_wanted: impl Fn(Option<&ServerCapabilities>) -> bool,
        also: Option<&str>,
    ) -> LookedUp {
        let _one_at_a_time = self.service.looking.lock().await;
        let key = self.serving.key();
        let known = self.gateway.with(|core| {
            let view = core.view();
            let known = &view.mine::<State>().services.known;
            known.get(&key).and_then(|its| its.learned.clone())
        });
        if let Some(known) = known.as_ref().filter(|known| !is_wanted(Some(known))) {
            return Ok(known.clone());
        }
        let before = known.as_deref();
        let lists = async {
            let (secrets, sign_in) = self.lets_in()?;
            let connected = self.greets(secrets.clone(), sign_in).await?;
            let client = connected.client.clone();
            let mut looks_with = EndsIfLeft(Some(connected));
            let listed = self.lists(&client, before, also).await?;
            self.keeps_unless_one_has_a_session(&mut looks_with);
            let still = self.lets_in()?;
            if (&still.0.0, still.1) != (&secrets.0, sign_in) {
                return Err(ANOTHER_SIGN_IN.into());
            }
            Ok((client, listed))
        };
        let took_too_long = |_| self.heard(Err(Refusal::took_too_long(String::new())));
        let (client, listed) = timeout(LONGEST_LOOK, lists)
            .await
            .unwrap_or_else(took_too_long)?;
        Ok(self.learns(client.hello(), listed, before))
    }

    async fn lists(
        &self,
        client: &Client,
        before: Option<&ServerCapabilities>,
        also: Option<&str>,
    ) -> std::result::Result<Listed, Refusal> {
        let mut listed = self.heard(client.list_tools().await)?;
        listed.events = match client.list_events().await {
            Ok(events) => Some(events),
            Err(why) => {
                tracing::warn!("exception.message" = %why.message, "couldn't list a connector's events");
                None
            }
        };
        let addresses = self.addresses(also);
        if !skills::are_served(client.hello()) {
            listed.skills = Some(skills::Found::none_of(addresses));
        } else if !addresses.is_empty() {
            let had = before
                .map(ServerCapabilities::found_skills)
                .unwrap_or_default();
            let mut its = skills::LookUps::of(&addresses, listed.skills, had);
            while let Some(uri) = its.asks() {
                let answer = client.request(skills::GET, json!({"uri": uri}));
                its.hears(&uri, answer).await;
            }
            listed.skills = Some(its.found());
        }
        Ok(listed)
    }

    fn learns(
        &self,
        hello: &Value,
        listed: Listed,
        before: Option<&ServerCapabilities>,
    ) -> Arc<ServerCapabilities> {
        let learned = Arc::new(ServerCapabilities::new(
            &self.serving,
            hello,
            listed,
            before,
        ));
        let described = ToolSummaries::of(&learned, &self.hidden()).tools;
        let mark = self.serving.server.mark();
        self.gateway.with(|core| {
            let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
                match self.serving.source {
                    ServerSource::Connector(id) => {
                        tools_described(step, id, mark, None, &described)?;
                    }
                    ServerSource::Service { id, .. } => {
                        super::skills::learn(step, id.into(), &described);
                    }
                    ServerSource::Extension { .. } | ServerSource::ExtensionTools { .. } => {}
                }
                let known = &step.mine::<State>().services.known;
                let mut now = known.get(&self.serving.key()).cloned().unwrap_or_default();
                now.learned = Some(learned.clone());
                now.tried = ConnectionStatus::connected(now_ms());
                now_known(step, &self.serving, now)
            });
            if let Err(error) = saved {
                tracing::warn!("exception.message" = %error, "couldn't keep what a connector has");
            }
            show_each(&mut core.view());
        });
        learned
    }

    fn looks_again_if_new(&self, entry: &Value) {
        let listed = self.known.learned.iter().flat_map(|its| &its.skills);
        let now = skills::Served::read(entry.clone()).ok();
        let is_known = now.is_some_and(|now| listed.clone().any(|its| *its == now));
        if let (false, Some(whose)) = (is_known, self.serving.whose()) {
            self.gateway
                .with(|core| probe::looks_later(&mut core.view(), whose));
        }
    }

    async fn learned(&self) -> LookedUp {
        let known = self.known.learned.clone();
        let is_old =
            |its: Option<&ServerCapabilities>| its.is_none_or(ServerCapabilities::is_stale);
        if let Some(known) = known.clone().filter(|its| !is_old(Some(its))) {
            return Ok(known);
        }
        let Some(known) = known else {
            return self.look(is_old, None).await;
        };
        match timeout(LOOKING_AGAIN, self.look(is_old, None)).await {
            Ok(looked) => Ok(looked.unwrap_or(known)),
            Err(_) => {
                if let Some(whose) = self.serving.whose() {
                    self.gateway
                        .with(|core| probe::looks_later(&mut core.view(), whose));
                }
                Ok(known)
            }
        }
    }
}

pub(super) fn secrets_of(
    view: &View,
    serving: &ServerConfig,
) -> std::result::Result<ServerSecrets, Refusal> {
    serving.secrets(|name| sign_ins::to_lend(view.index(), view.secrets(), name))
}

type LookedUp = std::result::Result<Arc<ServerCapabilities>, Refusal>;

fn finds_for_itself(view: &View, whose: ToolOwner) -> std::result::Result<ServerConfig, String> {
    let settings = &view.index().state;
    let its = of(settings, whose).filter(|_| is_on(settings, whose));
    its.ok_or_else(|| was_removed().to_string())
}

pub(super) fn is_gone(view: &View, whose: ToolOwner, uri: &str) -> bool {
    let listed = view.mine::<State>().skills.get(&whose);
    listed.is_some_and(|listed| listed.gone.contains(uri))
}

pub(super) async fn copy_of_a_skill(
    gateway: &Gateway,
    whose: ToolOwner,
    uri: &str,
    sum: &str,
) -> std::result::Result<Copy, NotWhole> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let that_one = |known: &ServerCapabilities| {
        let its = known.skills.iter().find(|its| its.uri == uri);
        its.filter(|its| its.sum().as_deref() == Some(sum)).cloned()
    };
    let fetches = async {
        let reached = Reached::with(gateway, &finds).await?;
        let its = match that_one(&*reached.learned().await?) {
            Some(its) => Some(its),
            None => {
                let now = reached.look(|_| true, None).await?;
                let is_listed = now.skills.iter().any(|its| its.uri == uri);
                if !is_listed && !gateway.with(|core| is_gone(&core.view(), whose, uri)) {
                    return Err(NOT_SAID.into());
                }
                that_one(&now)
            }
        };
        let Some(its) = its else {
            return Ok(Err(NotWhole::IsAnother(ANOTHER_VERSION.to_owned())));
        };
        let reads = |file| reached.request("resources/read", file, mcp::Elicitation::default());
        match skills::fetch(&its, reads).await {
            Ok(copy) => Ok(Ok(copy)),
            Err(NotWhole::IsAnother(why)) => {
                reached.look(|_| true, None).await?;
                Ok(Err(NotWhole::IsAnother(why)))
            }
            Err(NotWhole::Because(why)) => Err(why),
        }
    };
    let fetched = timeout(LONGEST_LOOK, unless_its_over(gateway, &finds, fetches)).await;
    let fetched = fetched.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())));
    fetched?
}

pub async fn looks_up_a_skill(
    gateway: &Gateway,
    whose: ToolOwner,
    uri: &str,
) -> std::result::Result<bool, Refusal> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let looks = async {
        let reached = Reached::with(gateway, &finds).await?;
        if !skills::are_served(&reached.learned().await?.hello) {
            return Ok(false);
        }
        let answer = reached
            .request(
                skills::GET,
                json!({"uri": uri}),
                mcp::Elicitation::default(),
            )
            .await;
        match answer.and_then(|answer| skills::Served::at(uri, answer)) {
            Err(why) if skills::isnt_there(&why) => return Ok(false),
            its => its?,
        };
        let has_it = |its: &ServerCapabilities| its.skills.iter().any(|its| its.uri == uri);
        let is_wanted = |its: Option<&ServerCapabilities>| !its.is_some_and(has_it);
        Ok(has_it(&*reached.look(is_wanted, Some(uri)).await?))
    };
    let looked = timeout(LOOKED_UP_WITHIN, unless_its_over(gateway, &finds, looks)).await;
    looked.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListedEvent {
    pub whose: ToolOwner,
    pub connector: String,
    pub event: EventDescriptor,
}

pub fn events_in(view: &View, target: ThreadTarget) -> Vec<ListedEvent> {
    let services = &view.mine::<State>().services;
    let mut all = vec![];
    for serving in all_in(&view.index().state, target) {
        let (Some(whose), Some(learned)) = (serving.whose(), services.learned(&serving)) else {
            continue;
        };
        all.extend(learned.events().iter().map(|event| ListedEvent {
            whose,
            connector: serving.name.clone(),
            event: event.clone(),
        }));
    }
    all
}

pub fn event_of(view: &View, whose: ToolOwner, name: &str) -> Option<EventDescriptor> {
    let serving = finds_for_itself(view, whose).ok()?;
    let learned = view.mine::<State>().services.learned(&serving)?;
    let mut all = learned.events().iter();
    all.find(|event| event.name == name).cloned()
}

pub fn without_events_listed(view: &View, target: ThreadTarget) -> Vec<ToolOwner> {
    let services = &view.mine::<State>().services;
    let all = all_in(&view.index().state, target).filter(|serving| {
        let learned = services.learned(serving);
        learned.is_none_or(|its| its.has_unlisted_events())
    });
    all.filter_map(|serving| serving.whose()).collect()
}

pub fn serves_in(settings: &Settings, target: ThreadTarget, whose: ToolOwner) -> bool {
    all_in(settings, target).any(|serving| serving.whose() == Some(whose))
}

pub fn called(settings: &Settings, target: ThreadTarget, name: &str) -> Option<ToolOwner> {
    let mut all = all_in(settings, target);
    let found = all.find(|serving| serving.name.eq_ignore_ascii_case(name));
    found?.whose()
}

pub fn is_signed_out(view: &View, whose: ToolOwner) -> bool {
    needs_a_sign_in(&view.index().state, whose) && !sign_ins::lasts(view, whose)
}

pub fn event_account(view: &View, whose: ToolOwner) -> std::result::Result<String, Refusal> {
    let serving = finds_for_itself(view, whose)?;
    let (secrets, _) = secrets_of(view, &serving)?;
    let signed_in = serving.signs_in().then_some(whose);
    let signed_in = signed_in.and_then(|whose| sign_ins::signed_in(view.secrets(), whose));
    let identity = json!([serving.key(), secrets, signed_in.map(SignedIn::began_ms)]);
    let hash = Sha256::digest(identity.to_string());
    Ok(hash[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn parent_of(gateway: &Gateway, thread: ThreadId) -> Option<ThreadId> {
    gateway.with(|core| {
        let view = core.view();
        let its = view.index().threads.get(&thread);
        its.and_then(|its| its.summary.parent)
    })
}

fn with_conversation(gateway: &Gateway, params: Value, connector: &str, thread: ThreadId) -> Value {
    let parent = parent_of(gateway, thread);
    conversation::named_in(params, connector, thread, parent)
}

async fn request_for_event(
    gateway: &Gateway,
    whose: ToolOwner,
    (thread, last_parent): (Option<ThreadId>, Option<ThreadId>),
    (method, params): (&str, Value),
    limit: Duration,
) -> std::result::Result<Value, Refusal> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let asks = async {
        let reached = Reached::with(gateway, &finds).await?;
        let params = match thread {
            Some(thread) => {
                let connector = reached.serving.leads();
                let parent = parent_of(gateway, thread).or(last_parent);
                conversation::named_in(params, &connector, thread, parent)
            }
            None => params,
        };
        let elicitation = mcp::Elicitation::default();
        reached.request(method, params, elicitation).await
    };
    let answered = timeout(limit, unless_its_over(gateway, &finds, asks)).await;
    answered.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())))
}

pub async fn poll_event(
    gateway: &Gateway,
    whose: ToolOwner,
    thread: Option<ThreadId>,
    asked: &PollRequest,
) -> std::result::Result<PollResult, Refusal> {
    let request = (events::POLL, asked.params());
    PollResult::read(
        request_for_event(gateway, whose, (thread, None), request, POLLED_WITHIN).await?,
    )
}

pub async fn subscribe_to_event(
    gateway: &Gateway,
    whose: ToolOwner,
    thread: Option<ThreadId>,
    asked: &SubscribeRequest,
) -> std::result::Result<Lease, Refusal> {
    let request = (events::SUBSCRIBE, asked.params());
    Lease::read(
        &request_for_event(gateway, whose, (thread, None), request, SUBSCRIBED_WITHIN).await?,
    )
}

pub async fn unsubscribe_from_event(
    gateway: &Gateway,
    whose: ToolOwner,
    conversation: (Option<ThreadId>, Option<ThreadId>),
    asked: &UnsubscribeRequest,
) -> std::result::Result<(), Refusal> {
    let request = (events::UNSUBSCRIBE, asked.params());
    request_for_event(gateway, whose, conversation, request, UNSUBSCRIBED_WITHIN).await?;
    Ok(())
}

pub async fn list_events_again(
    gateway: &Gateway,
    whose: ToolOwner,
) -> std::result::Result<Vec<EventDescriptor>, Refusal> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let looks = async {
        let reached = Reached::with(gateway, &finds).await?;
        Ok(reached.look(|_| true, None).await?.events().to_vec())
    };
    let looked = timeout(LOOKED_UP_WITHIN, unless_its_over(gateway, &finds, looks)).await;
    looked.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())))
}

pub(super) async fn look_again(gateway: &Gateway, whose: ToolOwner) -> Result<()> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let looks = async {
        for _ in 0..MOST_LOOKS {
            let reached = Reached::with(gateway, &finds).await?;
            match reached.look(|_| true, None).await {
                Err(why) if reached.serving.is_sign_in_error(&why) => {}
                Ok(_) => {
                    reached.is_let_in();
                    return Ok(());
                }
                Err(why) => return Err(why),
            }
        }
        Ok(())
    };
    let looked = unless_its_over(gateway, &finds, looks).await;
    let was_refused = matches!(&looked, Err(why) if why.cause == Cause::NotLetIn);
    if let Some(id) = whose.connector().filter(|_| was_refused) {
        finds_its_sign_in(gateway, id).await;
    }
    looked.map_err(|why| GatewayError::Worker(why.message.into()))
}

pub fn runs_there(
    view: &View,
    worker: DeviceId,
    thread: ThreadId,
) -> std::result::Result<ThreadTarget, String> {
    view.still_works().map_err(|error| error.to_string())?;
    let index = view.index();
    let listed = index.threads.get(&thread);
    let listed = listed.filter(|listed| listed.worker == worker);
    let target = listed.ok_or("this device doesn't run that thread")?.target;
    match target {
        ThreadTarget::Project(_) | ThreadTarget::Chat(_) => placement::runs(index, worker, target)?,
        ThreadTarget::Space(space) => placement::runs_space(index, worker, space)?,
    }
    Ok(target)
}

fn finds(
    view: &View,
    worker: DeviceId,
    asked: &AskConnector,
) -> std::result::Result<ServerConfig, String> {
    let target = runs_there(view, worker, asked.thread)?;
    let mut all = all_in(&view.index().state, target);
    let found = all.find(|serving| serving.leads() == asked.connector);
    found.ok_or_else(|| NOT_THERE.to_owned())
}

pub async fn until_its_listed(gateway: &Gateway, thread: ThreadId) {
    let is_listed = || gateway.with(|core| core.view().index().threads.contains_key(&thread));
    if is_listed() {
        return;
    }
    let mut news = gateway.with(|core| core.view().hear());
    let comes = async { while !is_listed() && !matches!(news.recv().await, Err(Closed)) {} };
    let _ = timeout(LISTED_WITHIN, comes).await;
}

struct PendingForm {
    gateway: Gateway,
    worker: DeviceId,
    cancel: Option<CancelElicitation>,
}

impl Drop for PendingForm {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let gateway = self.gateway.clone();
            let worker = self.worker;
            runtime.spawn(async move {
                let what = cancel.into();
                let sent = gateway.ask_device(None, worker, None, what, LOOKED_UP_WITHIN);
                let _ = sent.await;
            });
        }
    }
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
    let thread = asked.thread;
    let elicitation = asked
        .elicitation
        .filter(|_| method == "tools/call")
        .map(|call| {
            let gateway = gateway.clone();
            let next = AtomicU64::new(1);
            mcp::Elicitation::new(move |params| {
                let gateway = gateway.clone();
                let sequence = next.fetch_add(1, Ordering::Relaxed);
                async move {
                    let cancel = CancelElicitation {
                        thread,
                        call,
                        sequence,
                    };
                    let mut pending = PendingForm {
                        gateway: gateway.clone(),
                        worker,
                        cancel: Some(cancel),
                    };
                    let request = Elicit {
                        thread,
                        call,
                        sequence: Some(sequence),
                        params,
                    };
                    let form = request.into();
                    let reply = gateway.ask_device(None, worker, None, form, ELICIT_WITHIN);
                    match reply.await {
                        Ok(result) => {
                            pending.cancel = None;
                            result
                        }
                        Err(_) => meh_harness::elicitation::cancel_result(),
                    }
                }
            })
        })
        .unwrap_or_default();
    let params = match method {
        "tools/call" => with_conversation(gateway, params, &asked.connector, thread),
        _ => params,
    };
    let finds = |view: &View| finds(view, worker, &asked);
    unless_its_over(
        gateway,
        &finds,
        answers(gateway, &finds, method, params, elicitation),
    )
    .await
}

pub async fn read_resource(
    gateway: &Gateway,
    (id, target): (ExtensionId, ThreadTarget),
    still: &(dyn Fn(&View) -> bool + Send + Sync),
    uri: &str,
) -> Answer {
    let finds = |view: &View| {
        let mut all = services_for(&view.index().state, target).filter(|_| still(view));
        let its = all.find(|its| its.whose() == Some(id.into()));
        its.ok_or_else(|| NOT_THERE.to_owned())
    };
    let params = json!({ "uri": uri });
    let elicitation = mcp::Elicitation::default();
    let reads = answers(gateway, &finds, "resources/read", params, elicitation);
    let read = timeout(
        RESOURCE_READ_WITHIN,
        unless_its_over(gateway, &finds, reads),
    );
    read.await
        .unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())))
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
            let its = finds(&view).map_err(Refusal::from)?;
            secrets_of(&view, &its).map(drop)
        });
        Err(why.err().unwrap_or_else(|| NOT_THERE.into()))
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
    method: &str,
    params: Value,
    elicitation: mcp::Elicitation,
) -> Answer {
    let is_a_call = method == "tools/call";
    let service = live(gateway, finds)?;
    let _one_of_its_share = match is_a_call || mcp::is_passed_on(method) {
        true => Some(service.calls.acquire().await),
        false => None,
    };
    let reached = Reached::with(gateway, finds).await?;
    let answer = passed_on(&reached, method, params, elicitation).await;
    if !reached.known.tried.was_refused() {
        gateway.with(|core| {
            let mut view = core.view();
            let mut refused = turned_away(&view).into_iter();
            let its = refused.find(|whose| reached.serving.whose() == Some(*whose));
            if let Some(whose) = its {
                probe::looks_later(&mut view, whose);
            }
        });
    }
    answer
}

async fn passed_on(
    reached: &Reached<'_>,
    method: &str,
    params: Value,
    elicitation: mcp::Elicitation,
) -> Answer {
    match method {
        "initialize" => Ok(reached.learned().await?.hello.clone()),
        "tools/list" => Ok(json!({"tools": reached.learned().await?.tools})),
        skills::LIST => Ok(json!({"skills": reached.learned().await?.skills})),
        "tools/call" => reached.request(method, params, elicitation).await,
        skills::GET => {
            let answer = reached.request(method, params, elicitation).await?;
            reached.looks_again_if_new(&answer["skill"]);
            Ok(answer)
        }
        method if mcp::is_passed_on(method) => reached.request(method, params, elicitation).await,
        _ => Err(Refusal {
            code: rpc::NO_METHOD,
            ..Refusal::from(format!("meh doesn't support {method}"))
        }),
    }
}
