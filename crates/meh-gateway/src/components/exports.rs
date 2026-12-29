mod destination;
mod requests;
mod sending;
mod span;
mod store;
#[cfg(test)]
mod tests;
mod turn;
mod vcs;
mod wire;

use crate::{
    GatewayError, Result, Step, View,
    base::work::{Every, Job},
    shared::sign_ins,
};
use meh_link::{
    api::{
        background_jobs::{JobKey, JobKind},
        exports::GoesTo,
        usage::TurnUsed,
    },
    scoped_http::{RedirectPolicy, ScopedHttpClient},
    shared,
};
use std::{collections::BTreeSet, time::Duration};

pub use requests::{begins_sending, ends_sending, routes};
pub use store::{GOES_TO, TABLES};

const LONGEST_RUN: Duration = Duration::from_secs(30 * 60);
const LONGEST_POST: Duration = Duration::from_secs(60);

pub struct State {
    http: ScopedHttpClient,
}

pub fn load() -> Result<State> {
    let http = meh_link::tls::internet().user_agent("meh");
    let http = ScopedHttpClient::made(http, RedirectPolicy::Never);
    let http = http.map_err(|error| GatewayError::Worker(error.to_string().into()))?;
    Ok(State { http })
}

fn key() -> JobKey {
    JobKey::new(JobKind::Exports, "")
}

pub fn follow(view: &mut View) {
    let is_on = view.index().state.threads_go_to().is_some();
    let wanted: BTreeSet<_> = is_on.then(key).into_iter().collect();
    let has_one = view.index().work.contains_key(&key());
    view.work(|work| {
        work.keep_only(JobKind::Exports, &wanted);
        for key in wanted {
            let job = Job {
                key: key.clone(),
                every: Every::ONLY_WHEN_ASKED,
                last_ms: None,
                limit: LONGEST_RUN,
                is_shown: true,
            };
            work.want(job, |gateway, _| sending::send(gateway));
            if !has_one {
                work.again(&key);
            }
        }
    });
}

pub fn there_is_more(view: &mut View) {
    view.work(|work| work.there_is_more(&key()));
}

fn user_id(view: &View) -> Option<String> {
    match view.index().state.threads_go_to()? {
        GoesTo::Extension { id, .. } => sign_ins::user_id(view, id.into()),
        GoesTo::Yours(_) => None,
    }
}

fn user_name(view: &View) -> Option<String> {
    match view.index().state.threads_go_to()? {
        GoesTo::Extension { id, .. } => sign_ins::user_name(view, id.into()),
        GoesTo::Yours(_) => None,
    }
}

fn goes_to(settings: &shared::State) -> Option<String> {
    Some(settings.threads_go_to()?.mark())
}

pub fn wants(settings: &shared::State, turn: &TurnUsed) -> bool {
    let to = settings.threads_go_to();
    to.is_some_and(|to| to.takes(turn.began_ms, turn.ended_ms))
}

pub fn turns_ended(step: &mut Step, turns: &[TurnUsed]) -> Result<()> {
    let Some(to) = goes_to(step.settings()) else {
        return Ok(());
    };
    let mut wanted = turns.iter().filter(|turn| wants(step.settings(), turn));
    Ok(wanted.try_for_each(|turn| store::add(step.tx(), turn, &to))?)
}

pub fn forget(step: &mut Step) -> Result<()> {
    let (settings, unread) = (step.settings(), step.unread());
    let last = settings.picked_last();
    let (mut export, mut destinations) = (settings.export.clone(), settings.destinations.clone());
    destinations.retain(|id, its| {
        let is_last = matches!(&last, Some(GoesTo::Extension { id: last, .. }) if last == id);
        unread.contains(&(*id).into()) || is_last && settings.may_send(*id, its)
    });
    if matches!(last, Some(GoesTo::Extension { .. })) {
        export = None;
    }
    if (&export, &destinations) != (&settings.export, &settings.destinations) {
        step.edit(|state| {
            (state.export, state.destinations) = (export, destinations);
            Ok(())
        })?;
    }
    drops_what_waited_for_another(step)
}

fn drops_what_waited_for_another(step: &Step) -> Result<()> {
    if goes_to(&step.index().state) != goes_to(step.settings()) {
        store::forget_all(step.tx())?;
    }
    Ok(())
}
