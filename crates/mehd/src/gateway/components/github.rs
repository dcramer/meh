mod asking;
mod clicks;
mod git;
mod pulls;
mod repositories;
mod requests;
mod rules;
mod session;
#[cfg(test)]
mod tests;

use crate::{
    gateway::{
        Gateway, Result, Step, View,
        base::{Tx, work::Asking},
        shared::{
            access::Caller,
            trouble::{Result as Asked, Trouble},
        },
    },
    log_error, now_ms,
};
use meh_link::{
    answer::Failure,
    api::{News, Scope, work::Key},
};
use meh_proto::{id::DeviceId, known::Known};
use std::time::Duration;
use tokio::time::timeout;

pub use crate::gateway::shared::github::{App, GitHub, Places};
pub use asking::{peek, read};
pub use clicks::note_click;
pub use git::{carries, carry};
pub use pulls::{catch_up, change, for_device, get, note_panel, open, plan, thread_changed};
pub use repositories::{get_repositories, listed};
pub use requests::routes;
pub use session::{finish, keep_unsaved, renew_now, sign_out, start};

const SIGNED_OUT: Trouble = Trouble::SignedOut("GitHub");
const NO_ANSWER: &str = "GitHub was asked, but nothing about that came back";
const MOST_LOOKS: usize = 5;
const TOO_SLOW: &str = "GitHub took too long to answer. Try again in a minute";
const LONGEST_WAIT: Duration = Duration::from_secs(2 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pulls: pulls::Pulls,
    repositories: Option<repositories::Listed>,
    clicks: clicks::Clicks,
    sign_ins: session::SignIns,
    looks: u64,
    is_news_to_others: bool,
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        pulls: pulls::load(tx)?,
        ..State::default()
    })
}

pub fn show(view: &mut View) {
    pulls::show(view);
    follow(view);
    is_news_to_others(view);
}

pub fn follow(view: &mut View) {
    let could_ask = view.github().token().is_some();
    session::is_used(view);
    let account = session::account(view);
    let before = view.index().github.clone();
    let (is_new, can_ask_again) = (
        before != account,
        !could_ask && view.github().token().is_some(),
    );
    let mine = view.mine_mut::<State>();
    mine.is_news_to_others |= is_new || can_ask_again;
    if before.who != account.who {
        mine.repositories = None;
    }
    if is_new {
        view.show(News::GitHub { github: account });
    }
    session::plan(view);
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
            state.sign_ins.went(device);
        }
    });
}

struct Look {
    who: Option<String>,
    number: u64,
    asked_ms: u64,
}

impl Look {
    fn begins(view: &mut View, asked_ms: u64) -> Self {
        let who = view.index().github.who.clone();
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

    fn is_met_by<T>(self, known: &Known<T>, look: u64, now_ms: u64) -> bool {
        let is_recent = known.as_of_ms > self.after_ms && known.as_of_ms <= now_ms;
        is_recent || look > self.after_look
    }
}

enum Found<T> {
    There(Known<T>),
    Comes(Asking),
    Asked(Asking),
}

async fn found<T>(
    gateway: &Gateway,
    find: impl Fn(&mut View) -> Result<Found<T>>,
) -> Result<Known<T>> {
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
    Err(Trouble::Refused(NO_ANSWER.into()).into())
}

async fn ends(asking: Asking) -> Asked<std::result::Result<(), Failure>> {
    let ended = timeout(LONGEST_WAIT, asking.ends()).await;
    ended.map_err(|_| Trouble::Refused(TOO_SLOW.into()))
}

fn asks<T>(
    view: &mut View,
    key: Key,
    looks: impl Future<Output = Asked<()>> + Send + 'static,
) -> Result<Found<T>> {
    view.still_works()?;
    Ok(view.work(|work| match work.joins(&key) {
        Some(asking) => Found::Comes(asking),
        None => Found::Asked(work.once(key, LONGEST_LOOK, looks, now_ms())),
    }))
}

fn may_act(gateway: &Gateway, worker: DeviceId) -> Result<Caller> {
    gateway.with(|core| core.view().still_works())?;
    gateway.lets_in(worker, &[Scope::Member])
}

fn note(gateway: &Gateway, caller: &Caller, did: &[String]) {
    let noted = gateway.with(|core| core.note(caller, did));
    log_error("couldn't write the log", noted);
}
