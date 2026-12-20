mod destination;
mod requests;
mod sending;
mod span;
mod store;
#[cfg(test)]
mod tests;
mod turn;
mod wire;

use crate::gateway::{
    GatewayError, Result, Step, View,
    base::work::{Every, Job},
};
use meh_link::api::{
    usage::TurnUsed,
    work::{Key, Kind},
};
use reqwest::redirect::Policy;
use std::{collections::BTreeSet, time::Duration};

pub use requests::routes;
pub use store::TABLES;

const LONGEST_RUN: Duration = Duration::from_secs(30 * 60);
const LONGEST_POST: Duration = Duration::from_secs(60);

pub struct State {
    http: reqwest::Client,
}

pub fn load() -> Result<State> {
    let http = meh_link::tls::internet()
        .user_agent("meh")
        .redirect(Policy::none())
        .timeout(LONGEST_POST)
        .build();
    let http = http.map_err(|error| GatewayError::Worker(error.to_string().into()))?;
    Ok(State { http })
}

fn key() -> Key {
    Key::new(Kind::Exports, "")
}

pub fn follow(view: &mut View) {
    let is_on = view.index().state.export.is_some();
    let wanted: BTreeSet<_> = is_on.then(key).into_iter().collect();
    let has_one = view.index().work.contains_key(&key());
    view.work(|work| {
        work.keep_only(Kind::Exports, &wanted);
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
    let doing = view.index().work.get(&key());
    if doing.is_none_or(|doing| doing.trouble.is_none()) {
        view.work(|work| work.again(&key()));
    }
}

pub fn wants(view: &View, turn: &TurnUsed) -> bool {
    let export = view.index().state.export.as_ref();
    export.is_some_and(|export| turn.ended_ms >= export.since_ms)
}

pub fn turns_ended(step: &mut Step, turns: &[TurnUsed]) -> Result<()> {
    Ok(turns
        .iter()
        .try_for_each(|turn| store::add(step.tx(), turn))?)
}
