use super::{
    AT_MOST, EVERY, Error, State, are_shown, everyone, got_nothing, hearing, held, is_its,
    service::{Services, Session},
    unsaved::{Unsaved, save},
};
use crate::{
    gateway::{
        Gateway, Result, View,
        base::{
            secrets::Secret,
            work::{Did, Failed, Job, Next},
        },
    },
    now_ms,
};
use meh_link::shared::Whose;
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
};
use std::time::Duration;

const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(60);

enum Does {
    Rests(Next),
    Saves,
    Renews(Box<Renewing>),
}

struct Renewing {
    was: Secret,
    session: Session,
}

fn key(whose: Whose) -> Key {
    Key::new(Kind::SignIns, whose.to_string())
}

fn next(session: Option<&Session>, now: u64) -> Next {
    let next = session.and_then(|session| session.next_ms(now));
    next.map_or(Next::Never, Next::At)
}

fn job(whose: Whose) -> Job {
    Job {
        key: key(whose),
        every: EVERY,
        last_ms: None,
        limit: AT_MOST,
        is_shown: false,
    }
}

pub(super) fn saves_soon(view: &mut View, whose: Whose) {
    let now = now_ms();
    let soon = now + TRIES_AGAIN_AFTER.as_millis() as u64;
    view.work(|work| {
        work.want(job(whose), looks_after);
        work.at(&key(whose), soon, now);
    });
}

pub(super) fn want(view: &mut View) {
    let now = now_ms();
    let with_a_future = everyone(&view.index().state).filter(|whose| {
        let its = held(view.secrets(), *whose);
        its.is_some_and(|(_, session)| session.next_ms(now).is_some())
    });
    let jobs: Vec<_> = with_a_future.map(job).collect();
    view.work(|work| jobs.into_iter().for_each(|job| work.want(job, looks_after)));
}

pub(super) fn next_is_of(view: &mut View, whose: Whose, session: &Session) {
    let now = now_ms();
    if let Some(at) = session.next_ms(now) {
        view.work(|work| work.at(&key(whose), at, now));
    }
}

async fn looks_after(gateway: Gateway, which: String) -> Did {
    let Ok(whose) = which.parse() else {
        return Ok(Next::Never);
    };
    are_shown(&gateway);
    let services = services(&gateway);
    let _one_at_a_time = services.gets_one(whose).await;
    let does = gateway.with(|core| does(&core.view(), whose));
    match does {
        Does::Rests(next) => return Ok(next),
        Does::Saves => save(&gateway, whose, None)?,
        Does::Renews(its) => {
            let Renewing { was, session } = *its;
            let is_over = session.is_over();
            let renewed = renews(&gateway, whose, was, session).await;
            renewed.map_err(|error| {
                let soon = now_ms() + TRIES_AGAIN_AFTER.as_millis() as u64;
                Failed {
                    why: Failure::from(error),
                    next: (!is_over).then_some(Next::At(soon)),
                }
            })?;
        }
    }
    let now = now_ms();
    Ok(gateway.with(|core| {
        let held = held(core.view().secrets(), whose);
        next(held.as_ref().map(|(_, session)| session), now)
    }))
}

fn does(view: &View, whose: Whose) -> Does {
    let now = now_ms();
    if (view.mine::<State>().unsaved).contains_key(&whose) {
        return Does::Saves;
    }
    let held = held(view.secrets(), whose);
    let held = held.filter(|(_, session)| is_its(&view.index().state, whose, session));
    let Some((was, session)) = held else {
        return Does::Rests(Next::Never);
    };
    if !session.needs_renewing() && !is_to_renew(view, whose, &session) {
        return Does::Rests(next(Some(&session), now));
    }
    Does::Renews(Box::new(Renewing { was, session }))
}

fn is_to_renew(view: &View, whose: Whose, session: &Session) -> bool {
    let known = view.mine::<State>().heard.get(&whose);
    known.is_some_and(|known| known.is_to_renew(session))
}

fn services(gateway: &Gateway) -> Services {
    gateway.with(|core| core.view().mine::<State>().services.clone())
}

pub(super) async fn renews(
    gateway: &Gateway,
    whose: Whose,
    was: Secret,
    mut session: Session,
) -> Result<Session> {
    let (services, exchange) = gateway.with(|core| {
        let mut view = core.view();
        let mine = view.mine_mut::<State>();
        (mine.services.clone(), mine.exchanges.begins(whose))
    });
    let before = session.access().map(str::to_owned);
    match services.renew(whose, &mut session).await {
        Ok(()) if session.access() == before.as_deref() => {
            hearing::didnt_help(gateway, whose, before.as_deref());
        }
        Ok(()) => {}
        Err(Error::Over) => session.end(),
        Err(error) => {
            if !matches!(error, Error::Unreachable(_)) {
                hearing::didnt_help(gateway, whose, before.as_deref());
            }
            tracing::warn!("exception.message" = %error, "couldn't renew a sign-in");
            got_nothing(gateway, exchange, &error);
            return Err(error.into());
        }
    }
    let renewed = Unsaved {
        was: Some(was),
        is: Some(Secret::new(session.kept())),
        exchange,
    };
    save(gateway, whose, Some(renewed))?;
    Ok(session)
}

pub(super) fn renews_soon(view: &mut View, whose: Whose) {
    view.work(|work| {
        work.want(job(whose), looks_after);
        work.again(&key(whose));
    });
}

pub async fn until_renewed(gateway: &Gateway, whose: Whose) {
    let asking = gateway.with(|core| {
        let mut view = core.view();
        let (_, session) = held(view.secrets(), whose)?;
        let key = key(whose);
        if session.is_over() && session.needs_renewing() {
            return Some(view.work(|work| {
                work.want(job(whose), looks_after);
                work.now(&key, now_ms())
            }));
        }
        let is_due = is_to_renew(&view, whose, &session);
        view.work(|work| is_due.then(|| work.now_if_due(&key, now_ms())))
            .flatten()
    });
    if let Some(asked) = asking {
        let _ = asked.ends().await;
    }
}

pub async fn renew_now(gateway: &Gateway) {
    let asking: Vec<_> = gateway.with(|core| {
        let mut view = core.view();
        let all: Vec<_> = everyone(&view.index().state)
            .filter(|whose| held(view.secrets(), *whose).is_some())
            .collect();
        want(&mut view);
        let all = all.into_iter();
        view.work(|work| all.map(|id| work.now(&key(id), now_ms())).collect())
    });
    for asked in asking {
        let _ = asked.ends().await;
    }
}
