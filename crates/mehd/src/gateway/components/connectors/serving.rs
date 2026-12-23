#[cfg(test)]
pub mod tests;

use super::{
    State,
    state::{could_try, show_each},
    store, tools_described, trying, was_removed, whose_is,
};
use crate::{
    connectors::{
        Learned, Secrets, Serving, Source, Spoke, described::Described, services_in, serving,
        tried::Tried,
    },
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::{Tx, db::json},
        shared::{api::once, sign_ins},
    },
    mcp::{
        self, Address, Answer, Cause, Client, Hidden, Listed, Place, Refusal, Room,
        skills::{self, NotWhole, Whole},
    },
    now_ms,
    packs::as_text,
    rpc,
};
use axum::response::Response;
use meh_link::{
    api::{ConnectorUse, mcp::AskConnector, tools::ConnectorTools},
    place,
    shared::{McpServer, State as Settings, Whose},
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
pub(super) const BYTES_AT_ONCE: usize = 64 * 1024 * 1024;
const LOOKED_UP_WITHIN: Duration = Duration::from_secs(30);
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);
const MOST_LOOKS: usize = 2;
const LOOKING_AGAIN: Duration = Duration::from_secs(5);
const LISTED_WITHIN: Duration = Duration::from_secs(10);
const ANOTHER_SIGN_IN: &str = "somebody signed in to it again. Try again";
const IS_OFF: &str = "it was removed";
const NO_WAY_THERE: &str = "meh can't reach the internet from here";
pub(super) const NOBODY_LOOKED: &str = "nobody has looked at its tools yet";
const ANOTHER_VERSION: &str = "its connector has another version now";
const NOT_THERE: &str = "it was removed or changed since this agent started";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Services {
    known: BTreeMap<String, Known>,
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

pub(super) struct Connected {
    secrets: BTreeMap<String, String>,
    sign_in: Option<u64>,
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

    pub(super) fn learned(&self, serving: &Serving) -> Option<Arc<Learned>> {
        self.known.get(&serving.key())?.learned.clone()
    }

    fn live(&self, key: &str) -> Arc<Service> {
        let mut all = self.live.0.lock().unwrap();
        all.entry(key.to_owned()).or_default().clone()
    }

    pub(super) fn use_of(&self, serving: &Serving) -> ConnectorUse {
        let mut used = ConnectorUse::default();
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

pub(super) fn is_on(settings: &Settings, whose: Whose) -> bool {
    let id = whose.extension();
    id.is_none_or(|id| settings.has_on(id.as_str()))
}

pub(super) fn described(view: &View, whose: Whose) -> Result<ConnectorTools> {
    let its = of(&view.index().state, whose).ok_or_else(was_removed)?;
    let learned = view.mine::<State>().services.learned(&its);
    let learned = learned.ok_or_else(|| GatewayError::Worker(NOBODY_LOOKED.into()))?;
    let is = Described::of(&learned, &hidden(view, whose)).is;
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

pub(super) fn can_be_asked(view: &View, whose: Whose) -> bool {
    let index = view.index();
    let held = |name: &str| sign_ins::to_lend(index, view.secrets(), name);
    of(&index.state, whose).is_none_or(|its| its.secrets(held).is_ok())
}

fn needs_a_sign_in(settings: &Settings, whose: Whose) -> bool {
    settings.signs_in(whose) || of(settings, whose).is_some_and(|its| its.signs_in())
}

pub fn is_let_in(view: &View, whose: Whose) -> bool {
    !needs_a_sign_in(&view.index().state, whose) || sign_ins::lasts(view, whose)
}

pub(super) fn gives_skills(view: &View, whose: Whose) -> bool {
    let settings = &view.index().state;
    let can_be_reached = match needs_a_sign_in(settings, whose) {
        true => sign_ins::lasts(view, whose),
        false => can_be_asked(view, whose),
    };
    super::skills::is_there(settings, whose).is_ok() && is_on(settings, whose) && can_be_reached
}

pub(super) fn with_that_skill(view: &View, worker: DeviceId, sum: &str) -> BTreeMap<Whose, String> {
    if view.still_works().is_err() {
        return BTreeMap::new();
    }
    let index = view.index();
    let settings = &index.state;
    let mut has_it = BTreeMap::new();
    for (whose, agreed) in &settings.agreed_skills {
        let mut its = agreed.iter();
        let its = its.find(|(_, its)| its.is_on() && its.covers(Some(sum)));
        has_it.extend(its.map(|(uri, _)| (*whose, uri)));
    }
    has_it.retain(|whose, _| gives_skills(view, *whose));
    if has_it.is_empty() {
        return BTreeMap::new();
    }
    let projects = settings.projects.keys();
    let projects = projects.filter(|project| {
        let may_run = place::runs(index, worker, **project);
        may_run.is_ok() && place::can_have(index, worker, **project).is_ok()
    });
    let there = projects.flat_map(|project| serving(settings, *project, vec![], None));
    let there = there.filter_map(|its| {
        let whose = its.whose()?;
        Some((whose, (*has_it.get(&whose)?).clone()))
    });
    there.collect()
}

pub(super) fn kept_out(view: &View) -> BTreeSet<Whose> {
    let all = view.index().state.agreed_skills.keys().copied();
    all.filter(|whose| !is_let_in(view, *whose)).collect()
}

pub(super) fn hidden(view: &View, whose: Whose) -> Hidden {
    let its = of(&view.index().state, whose);
    let lent = || super::trying::lent(view, whose.connector()?).ok();
    let secrets = match its {
        Some(its) => secrets_of(view, &its).ok(),
        None => lent().map(|lent| (lent.0, None)),
    };
    let (secrets, token) = secrets.unwrap_or_default();
    Hidden::new(secrets.values(), token.as_ref())
}

pub(super) fn unknown(view: &View) -> Vec<Whose> {
    let (index, services) = (view.index(), &view.mine::<State>().services);
    let is_unknown = |whose: &Whose| {
        let its = of(&index.state, *whose);
        its.is_some_and(|its| !services.known.contains_key(&its.key()))
            && can_be_asked(view, *whose)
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

pub(super) fn turned_away(view: &View) -> Vec<Whose> {
    let settings = &view.index().state;
    let known = &view.mine::<State>().services.known;
    let connectors = settings.connectors.keys().map(|id| Whose::from(*id));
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
    let is = sign_ins::with_its_sign_in(gateway, was.clone()).await;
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

fn knows(gateway: &Gateway, serving: &Serving, change: impl FnOnce(&mut Known)) {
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

pub(super) fn now_known(step: &mut Step, serving: &Serving, now: Known) -> Result<()> {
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

fn serving_in(settings: &Settings, project: ProjectId) -> Vec<Serving> {
    let mut all = serving(settings, project, vec![], None);
    all.retain(Serving::is_a_service);
    all
}

fn all_in(settings: &Settings, project: ProjectId) -> impl Iterator<Item = Serving> {
    let all = serving_in(settings, project).into_iter();
    all.chain(services_in(settings, project))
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
            sign_ins::until_renewed(gateway, whose).await;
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

    fn lets_in(&self) -> std::result::Result<(Secrets, Option<u64>), Refusal> {
        let whose = self.serving.whose().filter(|_| self.serving.signs_in());
        self.gateway.with(|core| {
            let view = core.view();
            let sign_in = whose.and_then(|whose| sign_ins::signed_in_ms(view.secrets(), whose));
            Ok((secrets_of(&view, &self.serving)?, sign_in))
        })
    }

    async fn greets(
        &self,
        (secrets, token): Secrets,
        sign_in: Option<u64>,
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
        let place = Place::Web(Address {
            url: url.clone(),
            secrets: secrets.clone(),
            token,
            hears,
            settings: self.serving.settings(),
            room: Some(self.service.room.clone()),
            through: self.through.clone(),
        });
        let era = self.known.spoke.as_ref().and_then(Spoke::still);
        let client = Client::connect(&place, hidden, era).await;
        let client = Arc::new(self.heard(client)?);
        let now = whose.and_then(|whose| {
            self.gateway
                .with(|core| sign_ins::signed_in_ms(core.view().secrets(), whose))
        });
        if now != sign_in {
            return Err(ANOTHER_SIGN_IN.into());
        }
        if era != Some(client.era()) {
            let spoke = Spoke::now(client.era());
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
            Err(why) if self.serving.is_about_its_sign_in(why) => None,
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

    fn addresses(&self, also: Option<&str>) -> BTreeSet<String> {
        let Some(whose) = self.serving.whose() else {
            return BTreeSet::new();
        };
        let known = self
            .gateway
            .with(|core| core.view().index().state.addresses_of(whose));
        known.into_iter().chain(also.map(str::to_owned)).collect()
    }

    async fn look(
        &self,
        is_wanted: impl Fn(Option<&Learned>) -> bool,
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
            let connected = self.greets(secrets, sign_in).await?;
            let client = connected.client.clone();
            let mut looks_with = EndsIfLeft(Some(connected));
            let listed = self.lists(&client, before, also).await?;
            self.keeps_unless_one_has_a_session(&mut looks_with);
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
        before: Option<&Learned>,
        also: Option<&str>,
    ) -> std::result::Result<Listed, Refusal> {
        let mut listed = self.heard(client.list_tools().await)?;
        let addresses = self.addresses(also);
        if skills::are_served(client.hello()) && !addresses.is_empty() {
            let had = before.map(Learned::found_skills).unwrap_or_default();
            let mut its = skills::LookUps::of(&addresses, listed.skills, had);
            while let Some(uri) = its.asks() {
                let answer = client.request(skills::GET, json!({"uri": uri}));
                its.hears(&uri, answer).await;
            }
            listed.skills = Some(its.found());
        }
        Ok(listed)
    }

    fn learns(&self, hello: &Value, listed: Listed, before: Option<&Learned>) -> Arc<Learned> {
        let gone = listed.skills.as_ref().map(|found| found.gone.clone());
        let gone = gone.unwrap_or_default();
        let learned = Arc::new(Learned::new(&self.serving, hello, listed, before));
        let described = Described::of(&learned, &self.hidden()).is;
        let whose = self.serving.whose();
        let mark = self.serving.server.mark();
        self.gateway.with(|core| {
            let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
                match self.serving.source {
                    Source::Connector(id) => tools_described(step, id, mark, &described)?,
                    Source::Service { id, .. } => {
                        super::skills::learn(step, id.into(), &described)?;
                    }
                    Source::Extension { .. } => {}
                }
                if let Some(whose) = whose {
                    super::skills::are_gone(step, whose, &gone)?;
                }
                let known = &step.mine::<State>().services.known;
                let mut now = known.get(&self.serving.key()).cloned().unwrap_or_default();
                now.learned = Some(learned.clone());
                now.tried = Tried::listed(now_ms());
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
            return self.look(is_old, None).await;
        };
        match timeout(LOOKING_AGAIN, self.look(is_old, None)).await {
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

fn secrets_of(view: &View, serving: &Serving) -> std::result::Result<Secrets, Refusal> {
    serving.secrets(|name| sign_ins::to_lend(view.index(), view.secrets(), name))
}

type LookedUp = std::result::Result<Arc<Learned>, Refusal>;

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
                reached.look(|_| true, None).await?;
                Err(format!("{why}. Look at it again").into())
            }
        }
    };
    let read = timeout(LONGEST_LOOK, unless_its_over(gateway, &finds, reads)).await;
    let read = read.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())));
    read.map_err(|why| GatewayError::Worker(why.message.into()))
}

pub(super) async fn whole_skill(
    gateway: &Gateway,
    whose: Whose,
    uri: &str,
    sum: &str,
) -> std::result::Result<Whole, NotWhole> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let that_one = |known: &Learned| {
        let its = known.skills.iter().find(|its| its.uri == uri);
        its.filter(|its| its.sum().as_deref() == Some(sum)).cloned()
    };
    let fetches = async {
        let reached = Reached::with(gateway, &finds).await?;
        let its = match that_one(&*reached.learned().await?) {
            Some(its) => Some(its),
            None => that_one(&*reached.look(|_| true, None).await?),
        };
        let Some(its) = its else {
            return Ok(Err(NotWhole::IsAnother(ANOTHER_VERSION.to_owned())));
        };
        let reads = |file| reached.request("resources/read", file);
        match Whole::fetch(&its, reads).await {
            Ok(whole) => Ok(Ok(whole)),
            Err(NotWhole::IsAnother(why) | NotWhole::IsBroken(why)) => {
                let now = reached.look(|_| true, None).await?;
                match that_one(&now) {
                    Some(_) => Ok(Err(NotWhole::IsBroken(why))),
                    None => Ok(Err(NotWhole::IsAnother(why))),
                }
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
    whose: Whose,
    uri: &str,
) -> std::result::Result<bool, Refusal> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let looks = async {
        let reached = Reached::with(gateway, &finds).await?;
        if !skills::are_served(&reached.learned().await?.hello) {
            return Ok(false);
        }
        let answer = reached.request(skills::GET, json!({"uri": uri})).await;
        match answer.and_then(|answer| skills::Served::at(uri, answer)) {
            Err(why) if skills::isnt_there(&why) => return Ok(false),
            its => its?,
        };
        let has_it = |its: &Learned| its.skills.iter().any(|its| its.uri == uri);
        let is_wanted = |its: Option<&Learned>| !its.is_some_and(has_it);
        Ok(has_it(&*reached.look(is_wanted, Some(uri)).await?))
    };
    let looked = timeout(LOOKED_UP_WITHIN, unless_its_over(gateway, &finds, looks)).await;
    looked.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())))
}

pub(super) async fn look_again(gateway: &Gateway, whose: Whose) -> Result<()> {
    let finds = |view: &View| finds_for_itself(view, whose);
    let looks = async {
        for _ in 0..MOST_LOOKS {
            let reached = Reached::with(gateway, &finds).await?;
            match reached.look(|_| true, None).await {
                Err(why) if reached.serving.is_about_its_sign_in(&why) => {}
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
    let mut all = all_in(&view.index().state, project);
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

pub async fn ask(
    gateway: &Gateway,
    worker: DeviceId,
    asked: AskConnector,
    method: &str,
    params: Value,
) -> Answer {
    mcp::check(&params)?;
    until_its_listed(gateway, asked.thread).await;
    if method == skills::DIFFERS {
        return super::skills::differs(gateway, worker, &asked);
    }
    let finds = |view: &View| finds(view, worker, &asked);
    unless_its_over(gateway, &finds, answers(gateway, &finds, method, params)).await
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

async fn answers(gateway: &Gateway, finds: Finds<'_>, method: &str, params: Value) -> Answer {
    let is_a_call = method == "tools/call";
    let service = live(gateway, finds)?;
    let _one_of_its_share = match is_a_call || mcp::is_passed_on(method) {
        true => Some(service.calls.acquire().await),
        false => None,
    };
    let reached = Reached::with(gateway, finds).await?;
    let answer = passed_on(&reached, method, params).await;
    if !reached.known.tried.was_refused() {
        gateway.with(|core| {
            let mut view = core.view();
            let mut refused = turned_away(&view).into_iter();
            let its = refused.find(|whose| reached.serving.whose() == Some(*whose));
            if let Some(whose) = its {
                trying::looks_later(&mut view, whose);
            }
        });
    }
    answer
}

async fn passed_on(reached: &Reached<'_>, method: &str, params: Value) -> Answer {
    match method {
        "initialize" => Ok(reached.learned().await?.hello.clone()),
        "tools/list" => Ok(json!({"tools": reached.learned().await?.tools})),
        skills::LIST => Ok(json!({"skills": reached.learned().await?.skills})),
        "tools/call" => reached.request(method, params).await,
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
