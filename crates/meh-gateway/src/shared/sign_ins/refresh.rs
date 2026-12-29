use super::{
    AT_MOST, EVERY, Error, State, are_shown, auth_feedback, everyone, got_nothing, held, is_its,
    pending_saves::{Unsaved, save},
    service::{Services, Session},
};
use crate::{
    Gateway, Result, View,
    base::{
        secrets::Secret,
        work::{Did, Job, Next},
    },
    now_ms,
};
use meh_link::api::background_jobs::{JobKey, JobKind};
use meh_link::shared::ToolOwner;
use std::time::Duration;

const SAVES_AGAIN_AFTER: Duration = Duration::from_secs(60);
const RESTS_AT_LEAST: Duration = Duration::from_secs(10);

enum Does {
    Rests(Next),
    Saves,
    Renews(Box<Renewing>),
}

struct Renewing {
    was: Secret,
    session: Session,
}

fn key(whose: ToolOwner) -> JobKey {
    JobKey::new(JobKind::SignIns, whose.to_string())
}

fn next(session: Option<&Session>, now: u64) -> Next {
    let next = session.and_then(|session| session.next_ms(now));
    next.map_or(Next::Never, Next::At)
}

fn job(whose: ToolOwner) -> Job {
    Job {
        key: key(whose),
        every: EVERY,
        last_ms: None,
        limit: AT_MOST,
        is_shown: false,
    }
}

pub(super) fn saves_soon(view: &mut View, whose: ToolOwner) {
    let now = now_ms();
    let soon = now + SAVES_AGAIN_AFTER.as_millis() as u64;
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

pub(super) fn next_is_of(view: &mut View, whose: ToolOwner, session: &Session) {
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
            renews(&gateway, whose, was, session).await?;
        }
    }
    let now = now_ms();
    Ok(gateway.with(|core| {
        let held = held(core.view().secrets(), whose);
        next(held.as_ref().map(|(_, session)| session), now)
    }))
}

fn does(view: &View, whose: ToolOwner) -> Does {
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

fn is_to_renew(view: &View, whose: ToolOwner, session: &Session) -> bool {
    let known = view.mine::<State>().heard.get(&whose);
    known.is_some_and(|known| known.is_to_renew(session))
}

fn services(gateway: &Gateway) -> Services {
    gateway.with(|core| core.view().mine::<State>().services.clone())
}

pub(super) async fn renews(
    gateway: &Gateway,
    whose: ToolOwner,
    was: Secret,
    mut session: Session,
) -> Result<Session> {
    let (services, exchange) = gateway.with(|core| {
        let mut view = core.view();
        let mine = view.mine_mut::<State>();
        let network = mine.network(whose, &session.server);
        session.network = network.or(session.network);
        (mine.services.clone(), mine.exchanges.begins(whose))
    });
    let before = session.access().map(str::to_owned);
    let wanted_it = session.needs_renewing();
    let renewed = services.renew(whose, &mut session).await;
    let problem = renewed.as_ref().err().filter(|error| error.passes());
    auth_feedback::renewal_ended(gateway, whose, problem.map(ToString::to_string));
    match renewed {
        Ok(()) if session.access() == before.as_deref() => {
            auth_feedback::didnt_help(gateway, whose, before.as_deref());
        }
        Ok(()) => {}
        Err(Error::Over) => session.end(),
        Err(error) => {
            if !error.passes() {
                auth_feedback::didnt_help(gateway, whose, before.as_deref());
            }
            if wanted_it && matches!(error, Error::Refused(_)) {
                auth_feedback::wasnt_renewed(gateway, whose, &was);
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

pub(super) fn renews_soon(view: &mut View, whose: ToolOwner) {
    view.work(|work| {
        work.want(job(whose), looks_after);
        work.again(&key(whose));
    });
}

pub async fn until_renewed(gateway: &Gateway, whose: ToolOwner) {
    let asking = gateway.with(|core| {
        let mut view = core.view();
        let (was, session) = held(view.secrets(), whose)?;
        let (key, now) = (key(whose), now_ms());
        if !(session.is_over() && session.needs_renewing()) {
            let is_wanted = is_to_renew(&view, whose, &session);
            return is_wanted.then(|| view.work(|work| work.now_if_due(&key, now)))?;
        }
        let was_refused = auth_feedback::was_refused(&view, whose, &was);
        view.work(|work| {
            work.want(job(whose), looks_after);
            match was_refused {
                true => work.now_if_due(&key, now),
                false => work.now_unless_it_just_failed(&key, RESTS_AT_LEAST, now),
            }
        })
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
