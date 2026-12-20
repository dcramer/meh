mod ending;
mod openai;
mod renewing;
#[cfg(test)]
mod tests;

pub use openai::{Error, OpenAi};
pub use renewing::{keep_unsaved, renew_now, token_to_lend};

use super::{
    State,
    profiles::{self, New, no_keys_for},
    tried,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::secrets::{Given, Secret, SecretId},
        shared::{access::Caller, signing_in::NOT_OPEN},
    },
    harness::{AlsoTakes, one_that_takes},
    log_error, now_ms,
    packs::sum_of,
    secrets::chatgpt_name,
};
use meh_link::{
    answer::read,
    api::{
        FinishChatGpt, FoundAccount, Hidden, Lent, Scope,
        order::TryChatGpt,
        profiles::{ChatGptSignInStarted, FinishChatGptSignIn, StartChatGptSignIn},
        work::{Key, Kind},
    },
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use openai::{Attempt, Session};
use std::{collections::BTreeMap, time::Duration};

const STAYS_OPEN: Duration = Duration::from_secs(10 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(15 * 60);
const LONGEST: Duration = Duration::from_secs(20 * 60);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ChatGpt {
    openai: OpenAi,
    begun: BTreeMap<DeviceId, Begun>,
    finished: BTreeMap<DeviceId, Finished>,
    unsaved: renewing::All,
}

#[derive(Clone, Debug, PartialEq)]
struct Begun {
    attempt: Attempt,
    again: Option<ProfileId>,
    until_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Finished {
    back: String,
    until_ms: u64,
    is: SignedIn,
}

#[derive(Clone, Debug, PartialEq)]
struct SignedIn {
    profile: Option<ProfileId>,
    found: FoundAccount,
}

struct Back {
    address: String,
    device: DeviceId,
    to: Option<To>,
}

struct To {
    profile: ProfileId,
    group: Option<String>,
}

impl ChatGpt {
    pub(super) fn at(openai: OpenAi) -> Self {
        Self {
            openai,
            begun: BTreeMap::new(),
            finished: BTreeMap::new(),
            unsaved: BTreeMap::new(),
        }
    }

    fn went(&mut self, device: DeviceId) {
        self.begun.remove(&device);
        self.finished.remove(&device);
    }
}

pub(super) fn forget(step: &mut Step, devices: &[DeviceId]) {
    let devices = devices.to_vec();
    step.change(move |state: &mut State| {
        devices.iter().for_each(|its| state.chatgpt.went(*its));
    });
}

pub(super) fn follow(view: &mut View) {
    renewing::want(view);
    ending::want(view);
}

fn refused(why: &str) -> GatewayError {
    Error::Refused(why.to_owned()).into()
}

fn agent() -> Harness {
    one_that_takes(AlsoTakes::ChatGptPlan)
}

fn until_its_closed(now_ms: u64) -> u64 {
    now_ms + STAYS_OPEN.as_millis() as u64
}

fn secret(account: &str) -> SecretId {
    SecretId::ChatGpt {
        account: account.to_owned(),
    }
}

fn account_of(session: &Session) -> Account {
    Account::ChatGpt {
        id: session.id.clone(),
        email: session.email.clone(),
    }
}

fn signed_in_before(view: &View, profile: ProfileId) -> Result<Option<Session>> {
    let its = view.index().state.profiles.get(&profile);
    match its.ok_or_else(profiles::was_removed)?.account {
        Account::ChatGpt { ref id, .. } => {
            let held = renewing::held(view.mine(), view.secrets(), id);
            Ok(held.map(|(_, session)| session))
        }
        _ => Err(refused("that profile doesn't use a ChatGPT plan")),
    }
}

pub async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: StartChatGptSignIn,
) -> Result<ChatGptSignInStarted> {
    let StartChatGptSignIn { redirect, profile } = asked;
    let (openai, before) = gateway.with(|core| {
        let view = core.view();
        let before = profile.map(|id| signed_in_before(&view, id)).transpose()?;
        let openai = view.mine::<State>().chatgpt.openai.clone();
        Result::Ok((openai, before.flatten()))
    })?;
    let (url, attempt) = openai.begin(redirect, before).await?;
    gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let begun = &mut view.mine_mut::<State>().chatgpt.begun;
        begun.retain(|_, its| its.until_ms > now);
        let its = Begun {
            attempt,
            again: profile,
            until_ms: until_its_closed(now),
        };
        begun.insert(caller.device(), its);
        let noted = core.note(&caller, &["started signing in to ChatGPT".into()]);
        log_error("couldn't write the audit log", noted);
    });
    Ok(ChatGptSignInStarted { url })
}

pub async fn finish(
    gateway: Gateway,
    caller: Caller,
    asked: FinishChatGptSignIn,
) -> Result<ProfileId> {
    let FinishChatGptSignIn {
        back: Hidden(address),
        device,
        profile,
        group,
    } = asked;
    let to = Some(To { profile, group });
    let back = Back {
        address,
        device,
        to,
    };
    let SignedIn { profile, .. } = finishes_once(gateway, caller, back).await?;
    profile.ok_or_else(|| refused(NOT_OPEN))
}

pub async fn finish_before_v2(
    gateway: Gateway,
    caller: Caller,
    asked: FinishChatGpt,
) -> Result<FoundAccount> {
    let FinishChatGpt { back, worker } = asked;
    let back = Back {
        address: back,
        device: worker,
        to: None,
    };
    let SignedIn { found, .. } = finishes_once(gateway, caller, back).await?;
    Ok(found)
}

async fn finishes_once(gateway: Gateway, caller: Caller, back: Back) -> Result<SignedIn> {
    let by = caller.device();
    let mark = sum_of(back.address.as_bytes());
    let key = Key::new(Kind::FinishedSignIns, format!("chatgpt/{by}/{mark}"));
    let finishing = gateway.with(|core| {
        let mut view = core.view();
        if let Some(under_way) = view.work(|work| work.joins(&key)) {
            return Result::Ok(Some(under_way));
        }
        let now = now_ms();
        let mine = &mut view.mine_mut::<State>().chatgpt;
        mine.finished.retain(|_, its| its.until_ms > now);
        if mine.finished.get(&by).is_some_and(|its| its.back == mark) {
            return Ok(None);
        }
        let begun = mine.begun.get(&by).filter(|its| its.until_ms > now);
        let begun = begun.cloned().ok_or_else(|| refused(NOT_OPEN))?;
        let again = again(&view, &begun, &back)?;
        let mine = &mut view.mine_mut::<State>().chatgpt;
        mine.begun.remove(&by);
        let openai = mine.openai.clone();
        let finishes = finishes(gateway.clone(), caller, openai, begun.attempt, again, back);
        Ok(Some(
            view.work(|work| work.once(key, LONGEST, finishes, now)),
        ))
    })?;
    if let Some(finishing) = finishing {
        finishing.ends().await?;
    }
    gateway.with(|core| {
        let view = core.view();
        let finished = view.mine::<State>().chatgpt.finished.get(&by);
        let its = finished.filter(|its| its.back == mark);
        its.map(|its| its.is.clone())
            .ok_or_else(|| refused(NOT_OPEN))
    })
}

fn again(view: &View, begun: &Begun, back: &Back) -> Result<Option<ProfileId>> {
    let state = &view.index().state;
    let to = back.to.as_ref();
    if to.is_some_and(|to| begun.again.is_some_and(|again| again != to.profile)) {
        return Err(refused(NOT_OPEN));
    }
    let known = to.map(|to| to.profile);
    let known = known.filter(|id| state.profiles.contains_key(id));
    let again = begun.again.or(known);
    if again.is_some() {
        return Ok(again);
    }
    let group = to.and_then(|to| to.group.clone());
    no_keys_for(state, back.device, &group).map_or(Ok(None), Err)
}

async fn finishes(
    gateway: Gateway,
    caller: Caller,
    openai: OpenAi,
    attempt: Attempt,
    again: Option<ProfileId>,
    back: Back,
) -> Result<()> {
    let mark = sum_of(back.address.as_bytes());
    let session = openai.finish(attempt, &back.address).await?;
    let known = gateway.with(|core| {
        let view = core.view();
        let state = &view.index().state;
        again.or_else(|| state.profile_of(agent(), &account_of(&session)))
    });
    let by = caller.device();
    let signed_in = match known {
        Some(profile) => is_the_same(&gateway, &caller, profile, &session),
        None => is_new(&gateway, caller, back, &session).await,
    };
    if signed_in.is_err() {
        lets_go(&gateway, &openai, &session).await;
    }
    let is = signed_in?;
    gateway.with(|core| {
        let mut view = core.view();
        let finished = &mut view.mine_mut::<State>().chatgpt.finished;
        let until_ms = until_its_closed(now_ms());
        let back = mark;
        finished.insert(by, Finished { back, until_ms, is });
    });
    Ok(())
}

fn is_the_same(
    gateway: &Gateway,
    caller: &Caller,
    profile: ProfileId,
    session: &Session,
) -> Result<SignedIn> {
    let caller = gateway.lets_in(caller.device(), &[Scope::Profiles])?;
    let account = gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let (name, account) = whose(step, profile, session)?;
            let given = Some(Given::ByYou);
            let id = secret(&account);
            step.secrets().set(&id, session.kept(), given)?;
            step.log(format!("signed in to {name} again"));
            let email = session.email.clone();
            let its = account.clone();
            step.change(move |state: &mut State| drop(state.chatgpt.unsaved.remove(&its)));
            Ok(Account::ChatGpt { id: account, email })
        })
    })?;
    let found = FoundAccount {
        harness: agent(),
        account,
        models: vec![],
    };
    let profile = Some(profile);
    Ok(SignedIn { profile, found })
}

fn whose(step: &mut Step, profile: ProfileId, session: &Session) -> Result<(String, String)> {
    let its = step.settings().profiles.get(&profile);
    let its = its.ok_or_else(profiles::was_removed)?.clone();
    let another = || profiles::is_another(&its);
    let Account::ChatGpt { id, email } = &its.account else {
        return Err(another());
    };
    let held = step.secrets().get(&secret(id));
    let held = held.and_then(|held| Session::read(held.reveal()));
    let has_its_email = || {
        let both = email.as_ref().zip(session.email.as_ref());
        both.is_some_and(|(its, new)| its.eq_ignore_ascii_case(new))
    };
    let is_it = match &held {
        Some(held) => held.id == session.id && held.subject == session.subject,
        None => *id == session.id || has_its_email(),
    };
    match is_it {
        true => Ok((its.name.clone(), id.clone())),
        false => Err(another()),
    }
}

async fn is_new(
    gateway: &Gateway,
    caller: Caller,
    back: Back,
    session: &Session,
) -> Result<SignedIn> {
    let (by, account) = (caller.device(), account_of(session));
    super::adding::is_wanted(gateway, &caller, back.device, agent())?;
    let found = tries(gateway, &caller, back.device, account.clone(), session).await?;
    let caller = gateway.lets_in(by, &[Scope::Profiles])?;
    let kept = Secret::new(session.kept());
    let profile = gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let harness = agent();
            let Some(To { profile, group }) = back.to else {
                tried::works(step, by, harness, account, kept);
                return Ok(None);
            };
            let new = New {
                id: profile,
                group,
                harness,
                account,
                secret: Some(kept),
            };
            let id = profiles::takes(step, new)?;
            super::models_found(step, back.device, id, harness, found.models.clone())?;
            Ok(Some(id))
        })
    })?;
    Ok(SignedIn { profile, found })
}

async fn tries(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    account: Account,
    session: &Session,
) -> Result<FoundAccount> {
    let name = match &account {
        Account::ChatGpt { id, .. } => chatgpt_name(id),
        _ => return Err(refused("that isn't a ChatGPT plan")),
    };
    let lent = session.access().map(|token| (name, token.to_owned()));
    let what = TryChatGpt {
        account: account.clone(),
        lent: Lent(lent.into_iter().collect()),
    };
    let told = gateway.ask_device(caller, device, None, what.into(), ANSWERS_WITHIN);
    let found = read::<TryChatGpt>(told.await?)?;
    Ok(FoundAccount { account, ..found })
}

async fn lets_go(gateway: &Gateway, openai: &OpenAi, session: &Session) {
    let id = secret(&session.id);
    if gateway.with(|core| renewing::is_in_use(&core.view(), &session.id)) {
        return;
    }
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().must_end(&id, session.kept());
            Ok(())
        })
    });
    if saved.is_err()
        && let Err(error) = openai.revoke(session).await
    {
        tracing::warn!("exception.message" = %error, "couldn't end a ChatGPT sign-in that wasn't kept");
    }
}
