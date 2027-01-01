mod auth_feedback;
mod github_migration;
mod network;
mod oauth_apps;
mod pending_exchanges;
mod pending_saves;
mod refresh;
mod revocation;
mod service;
mod target;
#[cfg(test)]
mod tests;
mod value_kinds;

use super::{access::Caller, signing_in::NOT_OPEN};
use crate::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    base::{
        Tx,
        secrets::{EndingId, Given, Secret, SecretId, Secrets},
        stored_values::{self, ValueKind},
        work::Every,
    },
    now_ms,
};
use meh_daemon_common::{
    internet::Internet,
    packs::sum_of,
    secrets::{signs_in, whose_sign_in},
};
use meh_link::{
    api::{
        ConnectorSignIn, Index, Scope,
        background_jobs::{JobKey, JobKind},
        connectors::{FinishSignIn, SignInStarted, SignOut, SignedOut, StartSignIn},
    },
    scoped_http::ScopedHttpClient,
    servers::AUTHORIZATION,
    shared::{self, McpServer, ToolOwner},
};
use meh_proto::{
    extension::is_own,
    id::{ConnectorId, DeviceId},
};
use network::{ConnectorClients, Decided, origin_of};
use oauth_apps::Ends;
use pending_saves::Unsaved;
use service::{Attempt, Checked, Ended, Services, Session};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use target::Place;
use tokio::time::timeout;
use value_kinds::Kinds;

pub use auth_feedback::{Listener, answered, heard, hears, is_heard, is_heard_by, turned_away};
pub use github_migration::githubs_own_is_its_extensions;
pub use network::{Access, ConnectorClient, Network};
pub use oauth_apps::{App, BuiltIn, WithASecret};
pub use pending_saves::keep_unsaved;
pub use refresh::{renew_now, until_renewed};
pub use service::{Error, ServerAccess};

const FOUND_WITHIN: Duration = Duration::from_secs(15);
const SIGNED_OUT: Kinds = Kinds {
    connectors: ValueKind::SignedOut,
    accounts: ValueKind::SignedOutAccount,
};
const STAYS_OPEN: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(2 * 60);
const AT_MOST: Duration = Duration::from_secs(4 * 60);
const EVERY: Every = Every::always(Duration::from_secs(60 * 60));

type By = (ToolOwner, DeviceId);
type Then = fn(&mut View, &Caller, ToolOwner);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    services: Services,
    signed_out: BTreeMap<ToolOwner, u64>,
    still_open: pending_exchanges::StillOpen,
    begun: BTreeMap<By, Begun>,
    finished: BTreeMap<By, Finished>,
    sign_outs: BTreeMap<ToolOwner, u64>,
    exchanges: pending_exchanges::Exchanges,
    unsaved: pending_saves::All,
    heard: BTreeMap<ToolOwner, auth_feedback::Known>,
    listener: Option<Listener>,
    networks: BTreeMap<ConnectorId, Decided>,
}

#[derive(Clone, Debug, PartialEq)]
struct Begun {
    attempt: Attempt,
    began: Began,
    until_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Finished {
    back: String,
    until_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Began {
    installation: Option<String>,
    sign_outs: u64,
}

struct Finishing {
    whose: ToolOwner,
    begun: Begun,
    back: String,
    exchange: u64,
    then: Then,
}

impl State {
    pub fn load(tx: &Tx, internet: Internet, built_in: BuiltIn) -> Result<Self> {
        Ok(Self {
            services: Services::on(internet, built_in),
            signed_out: SIGNED_OUT.load(tx)?,
            still_open: pending_exchanges::load(tx)?,
            networks: stored_values::load_all(tx, ValueKind::ConnectorNetwork)?,
            ..Self::default()
        })
    }

    fn network(&self, whose: ToolOwner, url: &str) -> Option<Network> {
        let its = self.networks.get(&whose.connector()?)?;
        (its.origin == origin_of(url)).then_some(its.network)
    }

    fn sign_outs(&self, whose: ToolOwner) -> u64 {
        self.sign_outs.get(&whose).copied().unwrap_or_default()
    }

    fn went(&mut self, device: DeviceId) {
        self.begun.retain(|(_, by), _| *by != device);
        self.finished.retain(|(_, by), _| *by != device);
    }

    pub fn signed_out(&self) -> impl Iterator<Item = ToolOwner> {
        self.signed_out.keys().copied()
    }

    pub fn is_signed_out(&self, whose: ToolOwner) -> bool {
        self.signed_out.contains_key(&whose)
    }
}

fn refused(why: &str) -> GatewayError {
    Error::Refused(why.to_owned()).into()
}

fn signed_out_meanwhile() -> GatewayError {
    refused("you signed out meanwhile. Start again")
}

fn are_shown(gateway: &Gateway) {
    let shown = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            step.is_followed_anyway();
            Ok(())
        })
    });
    if let Err(error) = shown {
        tracing::warn!("exception.message" = %error, "couldn't show a sign-in");
    }
}

fn mark_of(back: &str) -> String {
    sum_of(back.as_bytes())
}

fn held(secrets: &Secrets, whose: ToolOwner) -> Option<(Secret, Session)> {
    let kept = secrets.get(&SecretId::SignIn { whose })?;
    Some((kept.clone(), Session::read(kept.reveal())?))
}

pub fn follow(view: &mut View) {
    refresh::want(view);
    revocation::want(view);
}

fn is_there(settings: &shared::State, whose: ToolOwner) -> bool {
    match whose {
        ToolOwner::Connector(id) => settings.connectors.contains_key(&id),
        ToolOwner::Extension(id) => settings.extensions.contains_key(id.as_str()),
    }
}

fn has_a_sign_in(settings: &shared::State, whose: ToolOwner) -> bool {
    match whose {
        ToolOwner::Connector(id) => settings.connectors.get(&id).is_some_and(signs_in),
        ToolOwner::Extension(id) => {
            let kept = settings.extensions.get(id.as_str());
            settings.has_on(id.as_str()) && kept.is_some_and(|kept| kept.account().is_some())
        }
    }
}

fn was_removed(whose: ToolOwner) -> GatewayError {
    let what = match whose {
        ToolOwner::Connector(_) => "connector",
        ToolOwner::Extension(_) => "extension",
    };
    GatewayError::Worker(format!("that {what} was removed").into())
}

pub fn name(settings: &shared::State, whose: ToolOwner) -> Result<String> {
    let name = match whose {
        ToolOwner::Connector(id) => settings.connectors.get(&id).map(|its| its.name.clone()),
        ToolOwner::Extension(id) => {
            let is_there = settings.extensions.contains_key(id.as_str());
            is_there.then(|| settings.extension_name(id.as_str()))
        }
    };
    name.ok_or_else(|| was_removed(whose))
}

fn everyone(settings: &shared::State) -> impl Iterator<Item = ToolOwner> {
    let connectors = settings.connectors.keys().map(|id| ToolOwner::from(*id));
    connectors.chain(settings.accounts.keys().map(|id| ToolOwner::from(*id)))
}

fn installation(settings: &shared::State, whose: ToolOwner) -> Option<String> {
    settings.installation(whose.extension()?.as_str())
}

fn is_its(settings: &shared::State, whose: ToolOwner, session: &Session) -> bool {
    let is_the_same = whose.extension().is_none_or(|id| settings.is_signed_in(id));
    is_the_same && Place::of(settings, whose).is_ok_and(|place| place.is_of(session))
}

pub fn of(view: &View, whose: ToolOwner) -> Option<ConnectorSignIn> {
    let (_, session) = held(view.secrets(), whose)?;
    Some(ConnectorSignIn {
        is_over: !can_come_back(view, whose),
        since_ms: session.since_ms,
        scopes: session.scopes(),
        who: session.who,
        can_sign_out: true,
    })
}

pub fn all(view: &View) -> BTreeMap<ToolOwner, ConnectorSignIn> {
    let all = everyone(&view.index().state);
    all.filter_map(|whose| Some((whose, of(view, whose)?)))
        .collect()
}

pub fn user_id(view: &View, whose: ToolOwner) -> Option<String> {
    let (_, session) = held(view.secrets(), whose)?;
    let is_its = is_its(&view.index().state, whose, &session);
    session.user_id.filter(|_| is_its)
}

pub fn user_name(view: &View, whose: ToolOwner) -> Option<String> {
    let (_, session) = held(view.secrets(), whose)?;
    let is_its = is_its(&view.index().state, whose, &session);
    session.name.filter(|_| is_its)
}

pub fn identity_in_step(
    step: &mut Step,
    whose: ToolOwner,
) -> Option<(Option<String>, Option<String>, Vec<String>)> {
    let secret = step.secrets().get(&SecretId::SignIn { whose })?;
    let session = Session::read(secret.reveal())?;
    if session.is_over() && !session.can_be_renewed() {
        return None;
    }
    let scopes = session.scopes();
    let user_id = is_its(step.settings(), whose, &session)
        .then_some(session.user_id)
        .flatten();
    Some((user_id, session.who, scopes))
}

pub fn guarded(view: &View) -> std::result::Result<ScopedHttpClient, &'static str> {
    let http = view.mine::<State>().services.guarded().cloned();
    http.ok_or("meh can't reach the internet from here")
}

pub fn may_want_one(server: &McpServer) -> bool {
    let is_bare =
        matches!(server, McpServer::Http { secrets, sign_in: false, .. } if secrets.is_empty());
    is_bare && !server.is_on_the_device()
}

pub async fn with_its_sign_in(
    gateway: &Gateway,
    whose: Option<ToolOwner>,
    mut server: McpServer,
) -> (McpServer, Option<Network>) {
    if !may_want_one(&server) {
        return (server, None);
    }
    let McpServer::Http { url, sign_in, .. } = &mut server else {
        return (server, None);
    };
    let (services, network) = gateway.with(|core| {
        let view = core.view();
        let mine = view.mine::<State>();
        let network = whose.and_then(|whose| mine.network(whose, url));
        (mine.services.clone(), network)
    });
    let checked = check_access(&services, url, network).await;
    *sign_in = checked.access == ServerAccess::NeedsSignIn;
    (server, checked.network)
}

pub fn why_not_renewed(view: &View, whose: ToolOwner) -> Option<String> {
    let (_, session) = held(view.secrets(), whose)?;
    let can_come_back = session.is_over() && can_come_back(view, whose);
    let known = view.mine::<State>().heard.get(&whose);
    known?.renewal_problem.clone().filter(|_| can_come_back)
}

async fn check_access(services: &Services, address: &str, network: Option<Network>) -> Checked {
    let checked = timeout(FOUND_WITHIN, services.check_access(address, network)).await;
    checked.unwrap_or_default()
}

pub async fn check_public_access(gateway: &Gateway, address: &str) -> ServerAccess {
    let services = gateway.with(|core| core.view().mine::<State>().services.clone());
    match services.is_guarded_on_the_internet(address) {
        true => {
            let checked = check_access(&services, address, Some(Network::Internet)).await;
            checked.access
        }
        false => ServerAccess::NoAnswer,
    }
}

pub fn internet<'a>(view: &'a View<'a>) -> &'a Internet {
    view.mine::<State>().services.internet()
}

#[cfg(test)]
pub fn trust_any_certificate(gateway: &Gateway) {
    gateway.with(|core| {
        let mut view = core.view();
        let services = &mut view.mine_mut::<State>().services;
        let build = || meh_link::tls::internet().tls_danger_accept_invalid_certs(true);
        *services = Services::through(build, services.internet().clone(), BuiltIn::default());
    });
}

pub fn token(settings: &shared::State, secrets: &Secrets, whose: ToolOwner) -> Option<String> {
    let (_, session) = held(secrets, whose)?;
    let is_its = is_its(settings, whose, &session);
    session.access().filter(|_| is_its).map(str::to_owned)
}

pub fn can_come_back(view: &View, whose: ToolOwner) -> bool {
    let held = held(view.secrets(), whose);
    held.is_some_and(|(held, session)| {
        let may_be_renewed =
            || session.can_be_renewed() && !auth_feedback::was_refused(view, whose, &held);
        !session.is_over() || may_be_renewed()
    })
}

pub fn lasts(view: &View, whose: ToolOwner) -> bool {
    let held = held(view.secrets(), whose);
    let is_its = held.is_some_and(|(_, session)| is_its(&view.index().state, whose, &session));
    is_its && can_come_back(view, whose)
}

pub fn to_lend(index: &Index, secrets: &Secrets, name: &str) -> Option<String> {
    match whose_sign_in(name) {
        Some(whose) => token(&index.state, secrets, whose),
        None => Some(secrets.called(name)?.reveal().to_owned()),
    }
}

pub fn is_your_doing(view: &View, whose: ToolOwner, now_ms: u64) -> bool {
    let mine = view.mine::<State>();
    let mut begun = mine.begun.iter();
    let is_open = begun.any(|((its, _), begun)| *its == whose && begun.until_ms > now_ms);
    is_open || mine.exchanges.is_under_way(whose) || mine.is_signed_out(whose)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedIn {
    at_ms: u64,
    since_ms: Option<u64>,
}

impl SignedIn {
    pub fn began_ms(self) -> u64 {
        self.since_ms.unwrap_or(self.at_ms)
    }
}

pub fn signed_in(secrets: &Secrets, whose: ToolOwner) -> Option<SignedIn> {
    held(secrets, whose).map(|(_, session)| SignedIn {
        at_ms: session.signed_in_ms,
        since_ms: session.since_ms,
    })
}

pub fn signed_in_ms(secrets: &Secrets, whose: ToolOwner) -> Option<u64> {
    held(secrets, whose).map(|(_, session)| session.signed_in_ms)
}

pub fn may_still_be_live(view: &View) -> BTreeSet<ToolOwner> {
    let now = now_ms();
    let ending = revocation::still_live(view.secrets(), now);
    let mine = view.mine::<State>();
    let all = pending_exchanges::whose(&mine.still_open, now).chain(ending);
    let all = all.chain(pending_saves::still_live(view, now));
    all.filter(|whose| is_there(&view.index().state, *whose))
        .collect()
}

pub fn forget(step: &mut Step) -> Result<()> {
    let mine = step.mine::<State>();
    let settings = step.settings();
    let unread = step.unread();
    let without_a_connector: Vec<_> = mine
        .networks
        .keys()
        .filter(|id| {
            !settings.connectors.contains_key(id) && !unread.contains(&ToolOwner::from(**id))
        })
        .copied()
        .collect();
    let is_over = |whose: &ToolOwner| !has_a_sign_in(settings, *whose) && !unread.contains(whose);
    let signed_out: Vec<_> = mine.signed_out().filter(is_over).collect();
    let is_gone = |whose: &&ToolOwner| !is_there(settings, **whose) && !unread.contains(*whose);
    let still_open: Vec<_> = mine.still_open.keys().filter(is_gone).copied().collect();
    for whose in signed_out {
        is_signed_out(step, whose, None)?;
    }
    for whose in still_open {
        pending_exchanges::changes(step, whose, BTreeMap::clear)?;
    }
    for id in without_a_connector {
        sets_network(step, id, None)?;
    }
    forget_those_for_another_place(step)
}

fn sets_network(step: &mut Step, id: ConnectorId, decided: Option<Decided>) -> Result<()> {
    stored_values::set(
        step.tx(),
        ValueKind::ConnectorNetwork,
        &id,
        decided.as_ref(),
    )?;
    step.change(move |state: &mut State| match decided {
        Some(decided) => drop(state.networks.insert(id, decided)),
        None => drop(state.networks.remove(&id)),
    });
    Ok(())
}

pub fn decides_network(
    step: &mut Step,
    id: ConnectorId,
    url: &str,
    network: Option<Network>,
) -> Result<()> {
    let is_its = step.settings().connectors.get(&id).is_some_and(
        |its| matches!(&its.server, McpServer::Http { url: its, .. } if origin_of(its) == origin_of(url)),
    );
    let is_decided = step.mine::<State>().network(id.into(), url).is_some();
    let Some(network) = network.filter(|_| is_its && !is_decided) else {
        return Ok(());
    };
    let decided = Decided {
        origin: origin_of(url),
        network,
    };
    sets_network(step, id, Some(decided))
}

pub fn has_learned_network(
    gateway: &Gateway,
    whose: ToolOwner,
    url: &str,
    network: Option<Network>,
) -> Option<Network> {
    let id = whose.connector().filter(|_| network.is_some())?;
    let saved = gateway.with(|core| {
        let is_known = core.view().mine::<State>().network(whose, url).is_some();
        match is_known {
            true => Ok(()),
            false => core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                decides_network(step, id, url, network)
            }),
        }
    });
    if let Err(error) = saved {
        meh_telemetry::report!(error, "couldn't save which network a connector is on");
    }
    gateway.with(|core| core.view().mine::<State>().network(whose, url))
}

pub fn connector_clients(
    view: &View,
    whose: ToolOwner,
    url: &str,
) -> (ConnectorClients, Option<Network>) {
    let mine = view.mine::<State>();
    (mine.services.clients().clone(), mine.network(whose, url))
}

pub fn forget_device(step: &mut Step, gone: DeviceId) {
    step.change(move |state: &mut State| state.went(gone));
}

fn forget_those_for_another_place(step: &mut Step) -> Result<()> {
    let settings = step.settings();
    let unread = step.unread();
    let known = everyone(settings).filter(|whose| !unread.contains(whose));
    let places = known.map(|whose| {
        let is_the_same = whose.extension().is_none_or(|id| {
            let is_coming = !is_own(id.as_str()) && !is_there(settings, whose);
            is_coming || settings.is_signed_in(id)
        });
        (whose, is_the_same, Place::of(settings, whose))
    });
    let places: Vec<_> = places.collect();
    for (whose, is_the_same, place) in places {
        let id = SecretId::SignIn { whose };
        let kept = step.secrets().get(&id);
        let is_over = match kept.map(|kept| Session::read(kept.reveal())) {
            Some(_) if !is_the_same => true,
            Some(Some(session)) => place.is_ok_and(|place| !place.is_of(&session)),
            Some(None) => false,
            None => true,
        };
        if is_over {
            step.secrets().remove(&id);
            auth_feedback::starts_over(step, whose);
            has_no_account(step, whose)?;
        }
    }
    Ok(())
}

fn has_no_account(step: &mut Step, whose: ToolOwner) -> Result<()> {
    let id = whose.extension();
    let has_one = |id: &meh_proto::extension::ExtensionId| {
        let settings = step.settings();
        settings.accounts.contains_key(id) || settings.prompt_projects.contains_key(id)
    };
    match id.filter(has_one) {
        Some(id) => step.edit(|state| {
            state.accounts.remove(&id);
            state.prompt_projects.remove(&id);
            Ok(())
        }),
        None => Ok(()),
    }
}

fn is_signed_out(step: &mut Step, whose: ToolOwner, since_ms: Option<u64>) -> Result<()> {
    stored_values::set(step.tx(), SIGNED_OUT.of(whose), &whose, since_ms.as_ref())?;
    step.change(move |state: &mut State| {
        let all = &mut state.signed_out;
        match since_ms {
            Some(since_ms) => drop(all.insert(whose, since_ms)),
            None => drop(all.remove(&whose)),
        }
    });
    Ok(())
}

pub async fn start(gateway: Gateway, caller: Caller, asked: StartSignIn) -> Result<SignInStarted> {
    let whose = asked.connector;
    let (place, network, installation, services, sign_outs, has_one) = gateway.with(|core| {
        let view = core.view();
        let (mine, settings) = (view.mine::<State>(), &view.index().state);
        let place = Place::of(settings, whose)?;
        let (installation, sign_outs) = (installation(settings, whose), mine.sign_outs(whose));
        let has_one = held(view.secrets(), whose).is_some();
        let network = match &place {
            Place::Server(url) => mine.network(whose, url),
            _ => None,
        };
        Result::Ok((
            place,
            network,
            installation,
            mine.services.clone(),
            sign_outs,
            has_one,
        ))
    })?;
    let (url, attempt) = services.begin(place, network, asked.redirect).await?;
    has_learned_network(&gateway, whose, attempt.server(), attempt.network());
    let url = match has_one {
        true => service::asking_which_account(url),
        false => url,
    };
    gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let mine = view.mine_mut::<State>();
        if mine.sign_outs(whose) != sign_outs {
            return Err(signed_out_meanwhile());
        }
        let begun = Begun {
            attempt,
            began: Began {
                installation,
                sign_outs,
            },
            until_ms: now + STAYS_OPEN.as_millis() as u64,
        };
        mine.begun.retain(|_, its| its.until_ms > now);
        mine.begun.insert((whose, caller.device()), begun);
        Ok(SignInStarted { url: url.into() })
    })
}

pub async fn finish(
    gateway: Gateway,
    caller: Caller,
    asked: FinishSignIn,
    then: Then,
) -> Result<()> {
    let FinishSignIn {
        connector: whose,
        back: meh_link::api::Hidden(back),
    } = asked;
    let by = (whose, caller.device());
    let mark = mark_of(&back);
    let key = JobKey::new(
        JobKind::FinishedSignIns,
        format!("{whose}/{}/{mark}", caller.device()),
    );
    let finishing = gateway.with(|core| {
        let mut view = core.view();
        if let Some(under_way) = view.work(|work| work.joins(&key)) {
            return Result::Ok(Some(under_way));
        }
        let now = now_ms();
        let mine = view.mine_mut::<State>();
        mine.finished.retain(|_, its| its.until_ms > now);
        let finished = mine.finished.get(&by);
        if finished.is_some_and(|its| its.back == mark) {
            return Ok(None);
        }
        let begun = mine.begun.remove(&by).filter(|its| its.until_ms > now);
        let finishing = Finishing {
            whose,
            begun: begun.ok_or_else(|| refused(NOT_OPEN))?,
            back,
            exchange: mine.exchanges.begins(whose),
            then,
        };
        let finishes = finishes(gateway.clone(), caller, finishing);
        Ok(Some(
            view.work(|work| work.once(key, AT_MOST, finishes, now)),
        ))
    })?;
    let Some(finishing) = finishing else {
        return Ok(());
    };
    let too_slow = |_| refused("that sign-in timed out. Start again");
    Ok(timeout(AT_MOST, finishing.ends())
        .await
        .map_err(too_slow)??)
}

async fn finishes(gateway: Gateway, caller: Caller, it: Finishing) -> Result<()> {
    let Finishing {
        whose,
        begun,
        back,
        exchange,
        then,
    } = it;
    let services = gateway.with(|core| core.view().mine::<State>().services.clone());
    let _one_at_a_time = services.gets_one(whose).await;
    let Begun { attempt, began, .. } = begun;
    let shared = services.gets_a_shared_one(attempt.shared_at()).await;
    let session = match services.finish(whose, attempt, &back).await {
        Ok(session) => session,
        Err(why) => {
            got_nothing(&gateway, exchange, &why);
            return Err(why.into());
        }
    };
    let caller = gateway.admits_again(&caller, &[Scope::Manage]);
    let kept = caller.and_then(|caller| {
        gateway.with(|core| {
            core.act(&caller, Keep::ForSure, |step| {
                is_signed_in(step, whose, &began, &session)?;
                pending_exchanges::has_exchanged(step, exchange, true)
            })?;
            let mut view = core.view();
            refresh::next_is_of(&mut view, whose, &session);
            let finished = Finished {
                back: mark_of(&back),
                until_ms: now_ms() + STAYS_OPEN.as_millis() as u64,
            };
            let mine = view.mine_mut::<State>();
            mine.finished.insert((whose, caller.device()), finished);
            then(&mut view, &caller, whose);
            Ok(())
        })
    });
    drop(shared);
    match &kept {
        Ok(()) => drop(pending_saves::save(&gateway, whose, None)),
        Err(_) => got_too_late(&gateway, &services, whose, session, exchange).await,
    }
    kept
}

fn is_signed_in(step: &mut Step, whose: ToolOwner, began: &Began, session: &Session) -> Result<()> {
    let place = Place::of(step.settings(), whose)?;
    let installation = installation(step.settings(), whose);
    if installation != began.installation {
        return Err(was_removed(whose));
    }
    if step.mine::<State>().sign_outs(whose) != began.sign_outs {
        return Err(signed_out_meanwhile());
    }
    if !place.is_of(session) {
        return Err(refused("its address has changed. Start again"));
    }
    let what = format!("signed in to {}", name(step.settings(), whose)?);
    let since_ms = since_for_the_same_person(step, whose, session).unwrap_or(step.now_ms());
    step.edit(|state| {
        let signed_in = shared::SignedIn {
            installation,
            since_ms,
            is_over: false,
        };
        if let Some(id) = whose.extension() {
            let changed = state.prompt_projects.get(&id).is_some_and(|its| {
                its.installation != signed_in.installation
                    || its.account_since_ms != Some(signed_in.since_ms)
            });
            if changed {
                state.prompt_projects.remove(&id);
            }
            state.accounts.insert(id, signed_in);
        }
        let its = whose.connector();
        let its = its.and_then(|id| state.connectors.get_mut(&id));
        if let Some(McpServer::Http {
            secrets, sign_in, ..
        }) = its.map(|its| &mut its.server)
        {
            *sign_in = true;
            secrets.retain(|header, _| !header.eq_ignore_ascii_case(AUTHORIZATION));
        }
        Ok(())
    })?;
    if let Some(id) = whose.connector() {
        decides_network(step, id, &session.server, session.network)?;
    }
    let id = SecretId::SignIn { whose };
    step.secrets()
        .set(&id, session.kept(), Some(Given::ByYou))?;
    is_signed_out(step, whose, None)?;
    auth_feedback::starts_over(step, whose);
    step.log(what);
    Ok(())
}

fn since_for_the_same_person(step: &mut Step, whose: ToolOwner, session: &Session) -> Option<u64> {
    let kept = step.secrets().get(&SecretId::SignIn { whose })?;
    let had = Session::read(kept.reveal())?;
    let settings = step.settings();
    let id = whose.extension().filter(|id| settings.is_signed_in(*id))?;
    let is_the_same = session.is_of_the_same_person(&had);
    is_the_same.then(|| settings.accounts[&id].since_ms)
}

fn got_nothing(gateway: &Gateway, exchange: u64, why: &Error) {
    let is_known = !matches!(why, Error::Unreachable(_));
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            pending_exchanges::has_exchanged(step, exchange, is_known)
        })
    });
    if let Err(error) = saved {
        meh_telemetry::report!(error, "couldn't save that a sign-in came to nothing");
    }
}

async fn got_too_late(
    gateway: &Gateway,
    services: &Services,
    whose: ToolOwner,
    session: Session,
    exchange: u64,
) {
    let to_end = Unsaved {
        was: None,
        is: Some(Secret::new(session.kept())),
        exchange,
    };
    let Err(error) = pending_saves::save(gateway, whose, Some(to_end)) else {
        return;
    };
    meh_telemetry::report!(error, "couldn't save a sign-in to end");
    match revocation::ends_alone(gateway, services, whose, &session, Ends::OnlyIt).await {
        Ok(Ended::There) => pending_saves::has_ended(gateway, whose, exchange),
        Ok(Ended::OnlyHere) => {}
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't end a sign-in");
        }
    }
}

pub async fn sign_out(
    gateway: Gateway,
    caller: Caller,
    asked: SignOut,
    then: fn(&mut View, ToolOwner),
) -> Result<SignedOut> {
    let SignOut { connector: whose } = asked;
    let ending = gateway.with(|core| {
        let ending = core.act(&caller, Keep::ForSure, |step| signs_out(step, whose))?;
        let mut view = core.view();
        then(&mut view, whose);
        let ends = ending.map(|id| view.work(|work| work.now(&revocation::key(id), now_ms())));
        Result::Ok(ends)
    })?;
    if let Some(ending) = ending {
        let _ = timeout(LONGEST, ending.ends()).await;
    }
    let live = gateway.with(|core| may_still_be_live(&core.view()));
    Ok(SignedOut {
        may_still_be_live: live.contains(&whose),
    })
}

pub fn ends(step: &mut Step, whose: ToolOwner) -> Result<()> {
    match has_a_sign_in(step.settings(), whose) {
        true => signs_out(step, whose).map(drop),
        false => Ok(()),
    }
}

fn signs_out(step: &mut Step, whose: ToolOwner) -> Result<Option<EndingId>> {
    let what = format!("signed out of {}", name(step.settings(), whose)?);
    let was_out = step.mine::<State>().is_signed_out(whose);
    let is_new = has_a_sign_in(step.settings(), whose) && !was_out;
    let ending = step.secrets().remove(&SecretId::SignIn { whose });
    auth_feedback::starts_over(step, whose);
    has_no_account(step, whose)?;
    if is_new {
        let now = step.now_ms();
        is_signed_out(step, whose, Some(now))?;
    }
    pending_exchanges::is_left_under_way(step, whose)?;
    step.log(what);
    step.change(move |mine: &mut State| {
        mine.begun.retain(|(its, _), _| *its != whose);
        mine.finished.retain(|(its, _), _| *its != whose);
        *mine.sign_outs.entry(whose).or_default() += 1;
    });
    Ok(ending)
}
