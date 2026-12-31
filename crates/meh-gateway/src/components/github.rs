mod account;
mod builds;
mod git;
mod graphql;
mod pending_actions;
mod pulls;
mod repositories;
mod requests;
mod rules;
#[cfg(test)]
pub mod tests;

use crate::{
    Gateway, Result, Step, View,
    base::{Tx, work::Asking},
    log_error, now_ms,
    shared::error::{Error, Result as Asked},
};
use meh_link::{
    api::{News, Scope, background_jobs::JobKey},
    rpc::RpcError,
};
use meh_proto::{cached::Cached, id::DeviceId};
use std::time::Duration;
use tokio::time::timeout;

pub use crate::shared::github::{GitHub, Places};
pub use account::{finish, sign_out, start};
pub use git::{carries, carry, has_pushed};
pub use graphql::{peek, read};
pub use pending_actions::note_click;
pub use pulls::{
    catch_up, change, get, note_panel, open, plan, that_a_device_asks_for, threads_changed,
};
pub use repositories::{get_repositories, listed};
pub use requests::routes;

const NO_ANSWER: &str = "GitHub was asked, but nothing about that came back";
const MOST_LOOKS: usize = 5;
const TOO_SLOW: &str = "GitHub took too long to answer. Try again in a minute";
const LONGEST_WAIT: Duration = Duration::from_secs(2 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pulls: pulls::Pulls,
    builds: builds::Builds,
    repositories: Option<repositories::Listed>,
    clicks: pending_actions::Clicks,
    looks: u64,
    last_asked_ms: u64,
    is_news_to_others: bool,
}

pub fn load(tx: &Tx) -> Result<State> {
    let pulls = pulls::load(tx)?;
    let last_asked_ms = pulls.ages().map(|(_, ms)| ms).max().unwrap_or(0);
    Ok(State {
        pulls,
        last_asked_ms,
        ..State::default()
    })
}

pub fn show(view: &mut View) {
    pulls::show(view);
    follow(view);
    is_news_to_others(view);
}

pub fn follow(view: &mut View) {
    let could_ask = view.github().is_signed_in();
    account::is_used(view);
    let account = account::account(view);
    let before = view.index().github.clone();
    let (is_new, can_ask_again) = (
        before != account,
        !could_ask && view.github().is_signed_in(),
    );
    let mine = view.mine_mut::<State>();
    mine.is_news_to_others |= is_new || can_ask_again;
    if before.who != account.who {
        mine.repositories = None;
    }
    if is_new {
        view.show(News::GitHub { github: account });
    }
    plan(view);
}

pub fn is_news_to_others(view: &mut View) -> bool {
    std::mem::take(&mut view.mine_mut::<State>().is_news_to_others)
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) {
    let gone = gone.to_vec();
    step.change(move |state: &mut State| {
        for device in gone {
            state.clicks.went(device);
            state.pulls.went(device);
        }
    });
}

struct Look {
    who: Option<String>,
    number: u64,
    asked_ms: u64,
}

impl Look {
    fn asked_ms(view: &mut View, now_ms: u64) -> u64 {
        let last = &mut view.mine_mut::<State>().last_asked_ms;
        let asked_ms = monotonic_asked_ms(*last, now_ms);
        *last = asked_ms;
        asked_ms
    }

    fn begins(view: &mut View, now_ms: u64) -> Self {
        let who = view.index().github.who.clone();
        let asked_ms = Self::asked_ms(view, now_ms);
        let looks = &mut view.mine_mut::<State>().looks;
        *looks += 1;
        Self {
            who,
            number: *looks,
            asked_ms,
        }
    }

    fn counts(&self, view: &View) -> bool {
        view.is_the_gateway() && view.index().github.who == self.who
    }
}

fn monotonic_asked_ms(last_ms: u64, now_ms: u64) -> u64 {
    if now_ms >= last_ms || meh_thread::clock_stepped_back(now_ms, last_ms) {
        now_ms
    } else {
        last_ms
    }
}

#[derive(Clone, Copy)]
struct Wanted {
    after_ms: u64,
    after_look: u64,
}

impl Wanted {
    fn since(view: &View, at_most: Duration, now_ms: u64) -> Self {
        Self {
            after_ms: now_ms.saturating_sub(at_most.as_millis() as u64),
            after_look: view.mine::<State>().looks,
        }
    }

    fn is_met_by<T>(self, known: &Cached<T>, look: u64, now_ms: u64) -> bool {
        let is_recent = known.as_of_ms > self.after_ms && known.as_of_ms <= now_ms;
        is_recent || look > self.after_look
    }
}

enum Found<T> {
    There(Cached<T>),
    Comes(Asking),
    Asked(Asking),
}

async fn found<T>(
    gateway: &Gateway,
    find: impl Fn(&mut View) -> Result<Found<T>>,
) -> Result<Cached<T>> {
    let mut may_be_older = true;
    for _ in 0..MOST_LOOKS {
        match gateway.with(|core| find(&mut core.view()))? {
            Found::There(known) => return Ok(known),
            Found::Comes(asking) if may_be_older => {
                may_be_older = false;
                drop(ends(asking).await?);
            }
            Found::Comes(asking) | Found::Asked(asking) => ends(asking).await??,
        }
    }
    Err(Error::Refused(NO_ANSWER.into()).into())
}

async fn ends(asking: Asking) -> Asked<std::result::Result<(), RpcError>> {
    let ended = timeout(LONGEST_WAIT, asking.ends()).await;
    ended.map_err(|_| Error::Refused(TOO_SLOW.into()))
}

fn asks<T>(
    view: &mut View,
    key: JobKey,
    looks: impl Future<Output = Asked<()>> + Send + 'static,
) -> Result<Found<T>> {
    view.still_works()?;
    Ok(view.work(|work| match work.joins(&key) {
        Some(asking) => Found::Comes(asking),
        None => Found::Asked(work.once(key, LONGEST_LOOK, looks, now_ms())),
    }))
}

fn may_act(gateway: &Gateway, worker: DeviceId) -> Result<()> {
    gateway.with(|core| core.view().still_works())?;
    gateway.admits(worker, &[Scope::Member])
}

fn note(gateway: &Gateway, worker: DeviceId, did: &[String]) {
    let noted = gateway.with(|core| core.note(worker, did));
    log_error("couldn't write the log", noted);
}
