use super::{
    super::{State, follow},
    EVERY, Error, got_nothing, held,
    service::{Services, Session},
    still_open,
};
use crate::{
    gateway::{
        Gateway, Keep, Result, View, While,
        base::{
            secrets::{Secret, SecretId},
            work::{Did, Failed, Job, Next},
        },
    },
    now_ms,
};
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
};
use meh_proto::id::ConnectorId;
use std::time::Duration;

const LONGEST: Duration = Duration::from_secs(2 * 60);
const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Renewed {
    was: Secret,
    is: Secret,
    exchange: u64,
}

enum Does {
    Rests(Next),
    Saves(Renewed),
    Renews(Box<Renewing>),
}

struct Renewing {
    was: Secret,
    session: Session,
    services: Services,
    exchange: u64,
}

fn key(connector: ConnectorId) -> Key {
    Key::new(Kind::SignIns, connector.to_string())
}

fn next(session: Option<&Session>, now: u64) -> Next {
    let next = session.and_then(|session| session.next_ms(now));
    next.map_or(Next::Never, Next::At)
}

pub(in super::super) fn want(view: &mut View) {
    let now = now_ms();
    let connectors = view.index().state.connectors.keys();
    let with_a_future = connectors.filter(|id| {
        let its = held(view.secrets(), **id);
        its.is_some_and(|(_, session)| session.next_ms(now).is_some())
    });
    let jobs = with_a_future.map(|id| Job {
        key: key(*id),
        every: EVERY,
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    });
    let jobs: Vec<_> = jobs.collect();
    view.work(|work| jobs.into_iter().for_each(|job| work.want(job, looks_after)));
}

pub(super) fn next_is_of(view: &mut View, connector: ConnectorId, session: &Session) {
    let now = now_ms();
    if let Some(at) = session.next_ms(now) {
        view.work(|work| work.at(&key(connector), at, now));
    }
}

async fn looks_after(gateway: Gateway, which: String) -> Did {
    let Ok(connector) = which.parse() else {
        return Ok(Next::Never);
    };
    let does = gateway.with(|core| {
        let mut view = core.view();
        follow(&mut view);
        does(&mut view, connector)
    });
    match does {
        Does::Rests(next) => return Ok(next),
        Does::Saves(renewed) => save(&gateway, connector, renewed)?,
        Does::Renews(its) => renews(&gateway, connector, *its).await?,
    }
    let now = now_ms();
    Ok(gateway.with(|core| {
        let held = held(core.view().secrets(), connector);
        next(held.as_ref().map(|(_, session)| session), now)
    }))
}

fn does(view: &mut View, connector: ConnectorId) -> Does {
    let now = now_ms();
    if let Some(unsaved) = view.mine::<State>().sign_ins.unsaved.get(&connector) {
        return Does::Saves(unsaved.clone());
    }
    let Some((was, session)) = held(view.secrets(), connector) else {
        return Does::Rests(Next::Never);
    };
    if !session.needs_renewing() {
        return Does::Rests(next(Some(&session), now));
    }
    let mine = &mut view.mine_mut::<State>().sign_ins;
    Does::Renews(Box::new(Renewing {
        was,
        session,
        services: mine.services.clone(),
        exchange: mine.exchanges.begins(connector),
    }))
}

async fn renews(
    gateway: &Gateway,
    connector: ConnectorId,
    its: Renewing,
) -> std::result::Result<(), Failed> {
    let Renewing {
        was,
        mut session,
        services,
        exchange,
    } = its;
    match services.renew(&mut session).await {
        Ok(()) => {}
        Err(Error::Over) => session.end(),
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't renew a connector's sign-in");
            got_nothing(gateway, exchange, &error);
            let soon = now_ms() + TRIES_AGAIN_AFTER.as_millis() as u64;
            return Err(Failed {
                why: Failure::from(error.to_string()),
                next: (!session.is_over()).then_some(Next::At(soon)),
            });
        }
    }
    let renewed = Renewed {
        was,
        is: Secret::new(session.kept()),
        exchange,
    };
    Ok(save(gateway, connector, renewed)?)
}

fn save(gateway: &Gateway, connector: ConnectorId, renewed: Renewed) -> Result<()> {
    gateway.with(|core| {
        let Renewed { was, is, exchange } = renewed.clone();
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let id = SecretId::SignIn { connector };
            match step.secrets().get(&id) == Some(&was) {
                true => step
                    .secrets()
                    .renew(&id.to_string(), is.reveal().to_owned()),
                false => drop(step.secrets().must_end(&id, is.reveal().to_owned())),
            }
            still_open::has_exchanged(step, exchange, true)
        });
        let mut view = core.view();
        let unsaved = &mut view.mine_mut::<State>().sign_ins.unsaved;
        match saved {
            Ok(()) => drop(unsaved.remove(&connector)),
            Err(_) => drop(unsaved.insert(connector, renewed)),
        }
        saved
    })
}

pub fn keep_unsaved(gateway: &Gateway) -> Result<()> {
    let unsaved = gateway.with(|core| core.view().mine::<State>().sign_ins.unsaved.clone());
    for (connector, renewed) in unsaved {
        save(gateway, connector, renewed)?;
    }
    Ok(())
}

pub async fn renew_now(gateway: &Gateway) {
    let asking: Vec<_> = gateway.with(|core| {
        let mut view = core.view();
        let connectors: Vec<_> = view.index().sign_ins.keys().copied().collect();
        want(&mut view);
        let all = connectors.into_iter();
        view.work(|work| all.map(|id| work.now(&key(id), now_ms())).collect())
    });
    for asked in asking {
        let _ = asked.ends().await;
    }
}
