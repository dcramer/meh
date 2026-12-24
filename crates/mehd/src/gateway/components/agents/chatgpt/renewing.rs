use super::{super::State, Error, OpenAi, openai::Session, secret};
use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While,
        base::{
            secrets::{Secret, Secrets},
            work::{Did, Every, Job, Next},
        },
    },
    now_ms,
    secrets::chatgpt_account,
};
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const LONGEST: Duration = Duration::from_secs(2 * 60);
const SAVES_AGAIN_AFTER: Duration = Duration::from_secs(60);
const HOURLY: Option<Duration> = Some(Duration::from_secs(60 * 60));
const EVERY: Every = Every {
    open: HOURLY,
    closed: HOURLY,
};

pub(super) type All = BTreeMap<String, Unsaved>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Unsaved {
    was: Secret,
    is: Secret,
}

struct Renewing {
    was: Secret,
    session: Session,
    openai: OpenAi,
}

pub(super) fn key(account: &str) -> Key {
    Key::new(Kind::SignIns, format!("chatgpt/{account}"))
}

pub(super) fn held(state: &State, secrets: &Secrets, account: &str) -> Option<(Secret, Session)> {
    let kept = secrets.get(&secret(account))?;
    let unsaved = state.chatgpt.unsaved.get(account);
    let newer = unsaved.filter(|it| it.was == *kept).map(|it| &it.is);
    let newest = newer.unwrap_or(kept);
    Some((kept.clone(), Session::read(newest.reveal())?))
}

pub(super) fn is_in_use(view: &View, client: &str) -> bool {
    let (state, secrets) = (view.mine(), view.secrets());
    let mut held = secrets
        .chatgpts()
        .filter_map(|its| held(state, secrets, &its));
    held.any(|(_, session)| session.id == client)
}

pub fn token_to_lend(state: &State, secrets: &Secrets, name: &str) -> Option<String> {
    let (_, session) = held(state, secrets, &chatgpt_account(name)?)?;
    session.access().map(str::to_owned)
}

pub(super) fn want(view: &mut View) {
    let (now, state) = (now_ms(), view.mine::<State>());
    let has_a_future = |account: &String| {
        let held = held(state, view.secrets(), account);
        held.is_some_and(|(_, session)| session.next_ms(now).is_some())
    };
    let with_a_future = view.secrets().chatgpts().filter(has_a_future);
    let unsaved = state.chatgpt.unsaved.keys().cloned();
    let accounts: BTreeSet<_> = unsaved.chain(with_a_future).collect();
    view.work(|work| {
        for account in accounts {
            let job = Job {
                key: key(&account),
                every: EVERY,
                last_ms: None,
                limit: LONGEST,
                is_shown: false,
            };
            work.want(job, looks_after);
        }
    });
}

pub(super) fn has_a_new_one(view: &mut View, account: &str) {
    view.work(|work| work.again(&key(account)));
}

async fn looks_after(gateway: Gateway, which: String) -> Did {
    let Some(account) = which.strip_prefix("chatgpt/") else {
        return Ok(Next::Never);
    };
    let saved = save(&gateway, account);
    match gateway.with(|core| due(&core.view(), account)) {
        Some(its) => renews(&gateway, account, its).await?,
        None => saved?,
    }
    Ok(gateway.with(|core| next(&core.view(), account)))
}

fn next(view: &View, account: &str) -> Next {
    let held = held(view.mine(), view.secrets(), account);
    let at = held.and_then(|(_, session)| session.next_ms(now_ms()));
    at.map_or(Next::Never, Next::At)
}

fn due(view: &View, account: &str) -> Option<Renewing> {
    let state = view.mine::<State>();
    let held = held(state, view.secrets(), account);
    let (was, session) = held.filter(|(_, session)| session.needs_renewing(now_ms()))?;
    Some(Renewing {
        was,
        session,
        openai: state.chatgpt.openai.clone(),
    })
}

async fn renews(gateway: &Gateway, account: &str, its: Renewing) -> Result<()> {
    let Renewing {
        was,
        mut session,
        openai,
    } = its;
    match openai.renew(&mut session).await {
        Ok(()) => {}
        Err(Error::Over) => session.end(),
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't renew a ChatGPT sign-in");
            return Err(Failure::from(error.to_string()).into());
        }
    }
    let is = Secret::new(session.kept());
    gateway.with(|core| {
        let mut view = core.view();
        let unsaved = &mut view.mine_mut::<State>().chatgpt.unsaved;
        unsaved.insert(account.to_owned(), Unsaved { was, is });
    });
    save(gateway, account)
}

fn keeps(step: &mut Step, account: &str, Unsaved { was, is }: &Unsaved) {
    let (id, secrets) = (secret(account), step.secrets());
    match secrets.get(&id) {
        Some(held) if held == was => secrets.renew(&id.to_string(), is.reveal().to_owned()),
        Some(_) => {}
        None => drop(secrets.must_end(&id, is.reveal().to_owned())),
    }
}

fn save(gateway: &Gateway, account: &str) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let unsaved = &view.mine::<State>().chatgpt.unsaved;
        let unsaved = unsaved.get(account).cloned();
        let Some(it) = unsaved else {
            return Ok(());
        };
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            keeps(step, account, &it);
            let account = account.to_owned();
            step.change(move |state: &mut State| drop(state.chatgpt.unsaved.remove(&account)));
            Ok(())
        });
        if let Err(error) = &saved {
            meh_telemetry::report!(error, "couldn't save a ChatGPT sign-in");
            let now = now_ms();
            let soon = now + SAVES_AGAIN_AFTER.as_millis() as u64;
            core.view().work(|work| work.at(&key(account), soon, now));
        }
        saved
    })
}

pub fn keep_unsaved(gateway: &Gateway) -> Result<()> {
    let accounts: Vec<_> = gateway.with(|core| {
        let view = core.view();
        let unsaved = view.mine::<State>().chatgpt.unsaved.keys();
        unsaved.cloned().collect()
    });
    let saved = accounts.iter().map(|account| save(gateway, account));
    saved.fold(Ok(()), Result::and)
}

pub async fn renew_now(gateway: &Gateway) {
    let asking: Vec<_> = gateway.with(|core| {
        let mut view = core.view();
        want(&mut view);
        let accounts: Vec<_> = view.secrets().chatgpts().collect();
        let all = accounts.iter();
        view.work(|work| all.map(|its| work.now(&key(its), now_ms())).collect())
    });
    for asked in asking {
        let _ = asked.ends().await;
    }
}
