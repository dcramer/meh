mod ending;
mod renewing;
mod service;
mod still_open;
#[cfg(test)]
mod tests;
mod unsaved;

use super::{State, follow, trying, was_removed};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::{
            Tx,
            kept::{self, KeptKind},
            secrets::{EndingId, Given, Secret, SecretId, Secrets},
            work::Every,
        },
        shared::{access::Caller, signing_in::NOT_OPEN},
    },
    now_ms,
    packs::sum_of,
    secrets::{connector_sign_in, is_sign_in, signs_in},
};
use meh_link::{
    api::{
        ConnectorSignIn, Index, Scope,
        connectors::{FinishSignIn, SignInStarted, SignOut, SignedOut, StartSignIn},
        work::{Key, Kind},
    },
    servers::AUTHORIZATION,
    shared::McpServer,
};
use meh_proto::id::{ConnectorId, DeviceId};
use service::{Attempt, Ended, Services, Session};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::time::timeout;
use unsaved::Unsaved;

pub use renewing::{renew_if_over, renew_now};
pub use service::Error;
pub use unsaved::keep_unsaved;
pub(super) use {ending::want as end, renewing::want as renew};

const STAYS_OPEN: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(2 * 60);
const HOURLY: Option<Duration> = Some(Duration::from_secs(60 * 60));
const EVERY: Every = Every {
    open: HOURLY,
    closed: HOURLY,
};

type By = (ConnectorId, DeviceId);

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SignIns {
    services: Services,
    signed_out: BTreeMap<ConnectorId, u64>,
    still_open: still_open::StillOpen,
    begun: BTreeMap<By, Begun>,
    finished: BTreeMap<By, Finished>,
    sign_outs: BTreeMap<ConnectorId, u64>,
    exchanges: still_open::Exchanges,
    unsaved: unsaved::All,
}

#[derive(Clone, Debug, PartialEq)]
struct Begun {
    attempt: Attempt,
    sign_outs: u64,
    until_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Finished {
    back: String,
    until_ms: u64,
}

struct Finishing {
    connector: ConnectorId,
    begun: Begun,
    back: String,
    exchange: u64,
}

impl SignIns {
    pub(super) fn load(tx: &Tx) -> Result<Self> {
        Ok(Self {
            signed_out: kept::kept(tx, KeptKind::SignedOut)?,
            still_open: kept::kept(tx, KeptKind::StillOpen)?,
            ..Self::default()
        })
    }

    fn sign_outs(&self, connector: ConnectorId) -> u64 {
        self.sign_outs.get(&connector).copied().unwrap_or_default()
    }

    pub(super) fn went(&mut self, device: DeviceId) {
        self.begun.retain(|(_, by), _| *by != device);
        self.finished.retain(|(_, by), _| *by != device);
    }

    pub(super) fn signed_out(&self) -> BTreeSet<ConnectorId> {
        self.signed_out.keys().copied().collect()
    }
}

fn refused(why: &str) -> GatewayError {
    Error::Refused(why.to_owned()).into()
}

fn signed_out_meanwhile() -> GatewayError {
    refused("you signed out meanwhile. Start again")
}

fn mark_of(back: &str) -> String {
    sum_of(back.as_bytes())
}

fn held(secrets: &Secrets, connector: ConnectorId) -> Option<(Secret, Session)> {
    let kept = secrets.get(&SecretId::SignIn { connector })?;
    Some((kept.clone(), Session::read(kept.reveal())?))
}

fn is_for(server: &McpServer, session: &Session) -> bool {
    matches!(server, McpServer::Http { url, .. } if *url == session.server)
}

fn address(index: &Index, connector: ConnectorId) -> Result<String> {
    let its = index.state.connectors.get(&connector);
    match &its.ok_or_else(was_removed)?.server {
        McpServer::Http { url, .. } => Ok(url.clone()),
        McpServer::Command { .. } => Err(refused("there's nothing to sign in to")),
    }
}

pub(super) fn shown(index: &Index, secrets: &Secrets) -> BTreeMap<ConnectorId, ConnectorSignIn> {
    let connectors = index.state.connectors.keys();
    let signed_in = connectors.filter_map(|id| {
        let (_, session) = held(secrets, *id)?;
        let sign_in = ConnectorSignIn {
            is_over: session.is_over(),
            since_ms: session.since_ms,
            scopes: session.scopes(),
            who: session.who,
            can_sign_out: true,
        };
        Some((*id, sign_in))
    });
    signed_in.collect()
}

pub fn to_lend(index: &Index, secrets: &Secrets, name: &str) -> Option<String> {
    let kept = secrets.called(name)?.reveal();
    if !is_sign_in(name) {
        return Some(kept.to_owned());
    }
    let session = Session::read(kept)?;
    let mut connectors = index.state.connectors.iter();
    let (_, its) = connectors.find(|(id, _)| connector_sign_in(**id) == name)?;
    let access = session.access().filter(|_| is_for(&its.server, &session));
    access.map(str::to_owned)
}

pub(super) fn may_still_be_live(view: &View) -> BTreeSet<ConnectorId> {
    let now = now_ms();
    let index = view.index();
    let ending = ending::still_live(view.secrets(), now);
    let mine = &view.mine::<State>().sign_ins;
    let all = still_open::connectors(&mine.still_open, now).chain(ending);
    let all = all.chain(unsaved::still_live(view, now));
    all.filter(|id| index.state.connectors.contains_key(id))
        .collect()
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    let mine = &step.mine::<State>().sign_ins;
    let (connectors, unread) = (&step.settings().connectors, step.unread_connectors());
    let is_used =
        |id: &&ConnectorId| unread.contains(*id) || connectors.get(*id).is_some_and(signs_in);
    let signed_out = mine.signed_out.keys().filter(|id| !is_used(id));
    let signed_out: Vec<_> = signed_out.copied().collect();
    let is_gone = |id: &&ConnectorId| !connectors.contains_key(*id) && !unread.contains(*id);
    let still_open: Vec<_> = mine.still_open.keys().filter(is_gone).copied().collect();
    for connector in signed_out {
        is_signed_out(step, connector, None)?;
    }
    for connector in still_open {
        still_open::changes(step, connector, BTreeMap::clear)?;
    }
    forget_those_for_another_address(step);
    Ok(())
}

fn forget_those_for_another_address(step: &mut Step) {
    let connectors = step.settings().connectors.iter();
    let servers: Vec<_> = connectors
        .map(|(id, its)| (*id, its.server.clone()))
        .collect();
    let secrets = step.secrets();
    for (connector, server) in servers {
        let id = SecretId::SignIn { connector };
        let held = secrets
            .get(&id)
            .and_then(|kept| Session::read(kept.reveal()));
        if held.is_some_and(|session| !is_for(&server, &session)) {
            secrets.remove(&id);
        }
    }
}

fn is_signed_out(step: &mut Step, connector: ConnectorId, since_ms: Option<u64>) -> Result<()> {
    kept::keep(
        step.tx(),
        KeptKind::SignedOut,
        &connector,
        since_ms.as_ref(),
    )?;
    step.change(move |state: &mut State| {
        let all = &mut state.sign_ins.signed_out;
        match since_ms {
            Some(since_ms) => drop(all.insert(connector, since_ms)),
            None => drop(all.remove(&connector)),
        }
    });
    Ok(())
}

pub async fn start(gateway: Gateway, caller: Caller, asked: StartSignIn) -> Result<SignInStarted> {
    let connector = asked.connector;
    let (address, services, sign_outs) = gateway.with(|core| {
        let view = core.view();
        let mine = &view.mine::<State>().sign_ins;
        let address = address(view.index(), connector)?;
        Result::Ok((address, mine.services.clone(), mine.sign_outs(connector)))
    })?;
    let (url, attempt) = services.begin(&address, asked.redirect).await?;
    gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let mine = &mut view.mine_mut::<State>().sign_ins;
        if mine.sign_outs(connector) != sign_outs {
            return Err(signed_out_meanwhile());
        }
        let begun = Begun {
            attempt,
            sign_outs,
            until_ms: now + STAYS_OPEN.as_millis() as u64,
        };
        mine.begun.retain(|_, its| its.until_ms > now);
        mine.begun.insert((connector, caller.device()), begun);
        Ok(SignInStarted { url })
    })
}

pub async fn finish(gateway: Gateway, caller: Caller, asked: FinishSignIn) -> Result<()> {
    let FinishSignIn {
        connector,
        back: meh_link::api::Hidden(back),
    } = asked;
    let by = (connector, caller.device());
    let mark = mark_of(&back);
    let key = Key::new(
        Kind::FinishedSignIns,
        format!("{connector}/{}/{mark}", caller.device()),
    );
    let finishing = gateway.with(|core| {
        let mut view = core.view();
        if let Some(under_way) = view.work(|work| work.joins(&key)) {
            return Result::Ok(Some(under_way));
        }
        let now = now_ms();
        let mine = &mut view.mine_mut::<State>().sign_ins;
        mine.finished.retain(|_, its| its.until_ms > now);
        let finished = mine.finished.get(&by);
        if finished.is_some_and(|its| its.back == mark) {
            return Ok(None);
        }
        let begun = mine.begun.remove(&by).filter(|its| its.until_ms > now);
        let finishing = Finishing {
            connector,
            begun: begun.ok_or_else(|| refused(NOT_OPEN))?,
            back,
            exchange: mine.exchanges.begins(connector),
        };
        let finishes = finishes(gateway.clone(), caller, finishing);
        Ok(Some(
            view.work(|work| work.once(key, LONGEST, finishes, now)),
        ))
    })?;
    let Some(finishing) = finishing else {
        return Ok(());
    };
    let too_slow = |_| refused("that took too long. Start again");
    Ok(timeout(LONGEST * 2, finishing.ends())
        .await
        .map_err(too_slow)??)
}

async fn finishes(gateway: Gateway, caller: Caller, it: Finishing) -> Result<()> {
    let Finishing {
        connector,
        begun,
        back,
        exchange,
    } = it;
    let services = gateway.with(|core| core.view().mine::<State>().sign_ins.services.clone());
    let session = match services.finish(begun.attempt, &back).await {
        Ok(session) => session,
        Err(why) => {
            got_nothing(&gateway, exchange, &why);
            return Err(why.into());
        }
    };
    let caller = gateway.lets_in(caller.device(), &[Scope::Admin]);
    let kept = caller.and_then(|caller| {
        gateway.with(|core| {
            core.act(&caller, Keep::ForSure, |step| {
                is_signed_in(step, connector, begun.sign_outs, &session)?;
                still_open::has_exchanged(step, exchange, true)
            })?;
            let mut view = core.view();
            renewing::next_is_of(&mut view, connector, &session);
            let finished = Finished {
                back: mark_of(&back),
                until_ms: now_ms() + STAYS_OPEN.as_millis() as u64,
            };
            let mine = &mut view.mine_mut::<State>().sign_ins;
            mine.finished.insert((connector, caller.device()), finished);
            trying::again(&mut view, &caller, connector);
            Ok(())
        })
    });
    match &kept {
        Ok(()) => drop(unsaved::save(&gateway, connector, None)),
        Err(_) => got_too_late(&gateway, &services, connector, session, exchange).await,
    }
    kept
}

fn is_signed_in(
    step: &mut Step,
    connector: ConnectorId,
    sign_outs: u64,
    session: &Session,
) -> Result<()> {
    let its = step.settings().connectors.get(&connector);
    let its = its.ok_or_else(was_removed)?;
    if step.mine::<State>().sign_ins.sign_outs(connector) != sign_outs {
        return Err(signed_out_meanwhile());
    }
    if !is_for(&its.server, session) {
        return Err(refused("its address was changed meanwhile. Start again"));
    }
    let what = format!("signed in to {}", its.name);
    step.edit(|state| {
        let its = state.connectors.get_mut(&connector);
        if let Some(McpServer::Http {
            secrets, sign_in, ..
        }) = its.map(|its| &mut its.server)
        {
            *sign_in = true;
            secrets.retain(|header, _| !header.eq_ignore_ascii_case(AUTHORIZATION));
        }
        Ok(())
    })?;
    let id = SecretId::SignIn { connector };
    step.secrets()
        .set(&id, session.kept(), Some(Given::ByYou))?;
    is_signed_out(step, connector, None)?;
    step.log(what);
    Ok(())
}

fn got_nothing(gateway: &Gateway, exchange: u64, why: &Error) {
    let is_known = !matches!(why, Error::Unreachable(_));
    let saved = gateway.with(|core| {
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            still_open::has_exchanged(step, exchange, is_known)
        });
        follow(&mut core.view());
        saved
    });
    if let Err(error) = saved {
        meh_telemetry::report!(error, "couldn't save that a sign-in came to nothing");
    }
}

async fn got_too_late(
    gateway: &Gateway,
    services: &Services,
    connector: ConnectorId,
    session: Session,
    exchange: u64,
) {
    let to_end = Unsaved {
        was: None,
        is: Some(Secret::new(session.kept())),
        exchange,
    };
    let Err(error) = unsaved::save(gateway, connector, Some(to_end)) else {
        return;
    };
    meh_telemetry::report!(error, "couldn't save a sign-in to end");
    match services.revoke(&session).await {
        Ok(Ended::There) => unsaved::has_ended(gateway, connector, exchange),
        Ok(Ended::OnlyHere) => {}
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't end a connector's sign-in");
        }
    }
}

pub async fn sign_out(gateway: Gateway, caller: Caller, asked: SignOut) -> Result<SignedOut> {
    let SignOut { connector } = asked;
    let ending = gateway.with(|core| {
        let ending = core.act(&caller, Keep::ForSure, |step| signs_out(step, connector))?;
        let mut view = core.view();
        follow(&mut view);
        let ends = ending.map(|id| view.work(|work| work.now(&ending::key(id), now_ms())));
        Result::Ok(ends)
    })?;
    if let Some(ending) = ending {
        let _ = timeout(LONGEST, ending.ends()).await;
    }
    let live = gateway.with(|core| may_still_be_live(&core.view()));
    Ok(SignedOut {
        may_still_be_live: live.contains(&connector),
    })
}

fn signs_out(step: &mut Step, connector: ConnectorId) -> Result<Option<EndingId>> {
    let its = step.settings().connectors.get(&connector);
    let its = its.ok_or_else(was_removed)?;
    let what = format!("signed out of {}", its.name);
    let is_new = signs_in(its) && !step.index().signed_out.contains(&connector);
    let ending = step.secrets().remove(&SecretId::SignIn { connector });
    if is_new {
        let now = step.now_ms();
        is_signed_out(step, connector, Some(now))?;
    }
    still_open::is_left_under_way(step, connector)?;
    step.log(what);
    step.change(move |state: &mut State| {
        let mine = &mut state.sign_ins;
        mine.begun.retain(|(its, _), _| *its != connector);
        mine.finished.retain(|(its, _), _| *its != connector);
        *mine.sign_outs.entry(connector).or_default() += 1;
    });
    Ok(ending)
}
