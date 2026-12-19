mod renewing;
#[cfg(test)]
mod tests;

use super::{State, note};
use crate::{
    gateway::{
        Gateway, Keep, Result, View,
        base::{
            secrets::{Given, Secret, SecretId},
            work::Asking,
        },
        shared::{
            access::Caller,
            github::{Attempt, GitHub, Session, refused},
            signing_in::NOT_OPEN,
        },
    },
    now_ms,
    packs::sum_of,
};
use meh_link::api::{
    GitHub as Account, Hidden, Scope,
    github::{
        FinishGitHubSignIn, GitHubSignInStarted, SignOutOfGitHub, SignedOutOfGitHub,
        StartGitHubSignIn,
    },
    work::{Key, Kind},
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeMap, time::Duration};
use tokio::time::timeout;

pub(super) use renewing::plan;
pub use renewing::{keep_unsaved, renew_now};

const GITHUB: SecretId = SecretId::GitHub;
const STAYS_OPEN: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SignIns {
    begun: BTreeMap<DeviceId, Begun>,
    finished: BTreeMap<DeviceId, Finished>,
    sign_outs: u64,
    in_use: Option<Secret>,
    unsaved: Option<Unsaved>,
    tried_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
struct Begun {
    attempt: Attempt,
    until_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Finished {
    back: String,
    until_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Unsaved {
    was: Secret,
    is: Secret,
}

impl SignIns {
    pub(super) fn went(&mut self, device: DeviceId) {
        self.begun.remove(&device);
        self.finished.remove(&device);
    }
}

fn until_its_closed(now_ms: u64) -> u64 {
    now_ms + STAYS_OPEN.as_millis() as u64
}

fn held(view: &View) -> Option<Secret> {
    let kept = view.secrets().get(&GITHUB)?;
    let unsaved = view.mine::<State>().sign_ins.unsaved.as_ref();
    let newer = unsaved.filter(|it| it.was == *kept).map(|it| &it.is);
    Some(newer.unwrap_or(kept).clone())
}

fn session(view: &View) -> Option<Session> {
    Session::read(held(view)?.reveal())
}

pub(super) fn is_used(view: &mut View) {
    let held = held(view);
    if view.mine::<State>().sign_ins.in_use != held {
        let session = session(view);
        view.github()
            .use_token(session.as_ref().and_then(Session::access));
        view.mine_mut::<State>().sign_ins.in_use = held;
    }
}

pub(super) fn account(view: &View) -> Account {
    view.github().account(session(view).as_ref())
}

pub async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: StartGitHubSignIn,
) -> Result<GitHubSignInStarted> {
    let url = gateway.with(|core| {
        let mut view = core.view();
        let (url, attempt) = view.github().begin(asked.redirect)?;
        let now = now_ms();
        let until_ms = until_its_closed(now);
        let begun = &mut view.mine_mut::<State>().sign_ins.begun;
        begun.retain(|_, its| its.until_ms > now);
        begun.insert(caller.device(), Begun { attempt, until_ms });
        Result::Ok(url)
    })?;
    note(&gateway, &caller, &["started signing in to GitHub".into()]);
    Ok(GitHubSignInStarted { url })
}

pub async fn finish(gateway: Gateway, caller: Caller, asked: FinishGitHubSignIn) -> Result<()> {
    let Hidden(back) = asked.back;
    let device = caller.device();
    let mark = sum_of(back.as_bytes());
    let key = Key::new(Kind::FinishedSignIns, format!("github/{device}/{mark}"));
    let finishing = gateway.with(|core| {
        let mut view = core.view();
        if let Some(under_way) = view.work(|work| work.joins(&key)) {
            return Result::Ok(Some(under_way));
        }
        let now = now_ms();
        let mine = &mut view.mine_mut::<State>().sign_ins;
        mine.finished.retain(|_, its| its.until_ms > now);
        let finished = mine.finished.get(&device);
        if finished.is_some_and(|its| its.back == mark) {
            return Ok(None);
        }
        let begun = mine.begun.remove(&device);
        let begun = begun.filter(|its| its.until_ms > now);
        let attempt = begun.ok_or_else(|| refused(NOT_OPEN))?.attempt;
        let finishes = finishes(gateway.clone(), caller, attempt, back, mine.sign_outs);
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

enum Saved<T> {
    After(Asking),
    Is(T),
}

async fn finishes(
    gateway: Gateway,
    caller: Caller,
    attempt: Attempt,
    back: String,
    sign_outs: u64,
) -> Result<()> {
    let github = gateway.with(|core| core.view().github().clone());
    let session = github.finish(attempt, &back).await?;
    let saved = is_signed_in(&gateway, &caller, &session, &back, sign_outs).await;
    if saved.is_err() {
        ends_if_nobody_is_signed_in(&gateway, &github, &session).await;
    }
    saved
}

async fn is_signed_in(
    gateway: &Gateway,
    caller: &Caller,
    session: &Session,
    back: &str,
    sign_outs: u64,
) -> Result<()> {
    loop {
        let caller = gateway.lets_in(caller.device(), &[Scope::Admin])?;
        let saved = gateway.with(|core| {
            let mut view = core.view();
            if let Some(renewing) = view.work(|work| work.joins(&renewing::key())) {
                return Result::Ok(Saved::After(renewing));
            }
            if view.mine::<State>().sign_ins.sign_outs != sign_outs {
                return Err(refused("you signed out meanwhile. Start again").into());
            }
            core.act(&caller, Keep::ForSure, |step| {
                let given = Some(Given::ByYou);
                step.secrets().set(&GITHUB, session.kept(), given)?;
                step.log("signed in to GitHub".into());
                Ok(())
            })?;
            let finished = Finished {
                back: sum_of(back.as_bytes()),
                until_ms: until_its_closed(now_ms()),
            };
            let mut view = core.view();
            let mine = &mut view.mine_mut::<State>().sign_ins;
            mine.finished.insert(caller.device(), finished);
            Ok(Saved::Is(()))
        })?;
        match saved {
            Saved::Is(()) => return Ok(()),
            Saved::After(renewing) => drop(renewing.ends().await),
        }
    }
}

async fn ends_if_nobody_is_signed_in(gateway: &Gateway, github: &GitHub, session: &Session) {
    let is_nobody = gateway.with(|core| core.view().secrets().get(&GITHUB).is_none());
    if is_nobody && let Err(error) = github.revoke(session).await {
        tracing::warn!("exception.message" = %error, "couldn't end a GitHub sign-in that wasn't kept");
    }
}

pub async fn sign_out(
    gateway: Gateway,
    caller: Caller,
    _: SignOutOfGitHub,
) -> Result<SignedOutOfGitHub> {
    let session = loop {
        let saved = gateway.with(|core| {
            let mut view = core.view();
            if let Some(renewing) = view.work(|work| work.joins(&renewing::key())) {
                return Result::Ok(Saved::After(renewing));
            }
            let session = session(&view);
            core.act(&caller, Keep::ForSure, |step| {
                step.secrets().remove(&GITHUB);
                step.log("signed out of GitHub".into());
                Ok(())
            })?;
            let mut view = core.view();
            let mine = &mut view.mine_mut::<State>().sign_ins;
            mine.begun.clear();
            mine.finished.clear();
            mine.sign_outs += 1;
            mine.unsaved = None;
            Ok(Saved::Is(session))
        })?;
        match saved {
            Saved::Is(session) => break session,
            Saved::After(renewing) => drop(renewing.ends().await),
        }
    };
    let mut signed_out = SignedOutOfGitHub::default();
    if let Some(session) = session.filter(|session| !session.account().is_over) {
        let github = gateway.with(|core| core.view().github().clone());
        if let Err(error) = github.revoke(&session).await {
            tracing::warn!("exception.message" = %error, "couldn't end the GitHub sign-in");
            signed_out.may_still_be_live = true;
        }
    }
    Ok(signed_out)
}
