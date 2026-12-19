use super::{super::State, GITHUB, LONGEST, Unsaved, held};
use crate::{
    gateway::{
        Gateway, Keep, Result, View, While,
        base::{
            secrets::Secret,
            work::{Did, Every, Job, Next},
        },
        shared::{
            github::{GitHub, Session},
            trouble::Trouble,
        },
    },
    now_ms,
};
use meh_link::api::work::{Key, Kind};
use std::time::Duration;

const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(60);
const HOURLY: Option<Duration> = Some(Duration::from_secs(60 * 60));
const EVERY: Every = Every {
    open: HOURLY,
    closed: HOURLY,
};

pub fn key() -> Key {
    Key::new(Kind::SignIns, "github")
}

fn due_ms(view: &View) -> Option<u64> {
    let github = view.github();
    if view.mine::<State>().sign_ins.unsaved.is_some() {
        return Some(0);
    }
    let session = super::session(view).filter(|_| github.can_sign_in())?;
    session.renews_ms(github.token().is_none())
}

fn wants(view: &mut View) {
    let job = Job {
        key: key(),
        every: EVERY,
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, looks_after));
}

pub fn plan(view: &mut View) {
    if view.work(|work| work.joins(&key())).is_some() {
        return;
    }
    let now = now_ms();
    let Some(due) = due_ms(view) else {
        view.work(|work| work.stop(&key()));
        return;
    };
    let tried = view.mine::<State>().sign_ins.tried_ms;
    let rests = tried.map(|tried| tried.min(now) + TRIES_AGAIN_AFTER.as_millis() as u64);
    wants(view);
    view.work(|work| work.at(&key(), due.max(rests.unwrap_or_default()), now));
}

async fn looks_after(gateway: Gateway, _: String) -> Did {
    if gateway.with(|core| core.view().mine::<State>().sign_ins.unsaved.is_some()) {
        tried(&gateway);
        keep_unsaved(&gateway)?;
    }
    let due = gateway.with(|core| {
        let view = core.view();
        let is_due = due_ms(&view).is_some_and(|at| at <= now_ms());
        let was = held(&view).filter(|_| is_due)?;
        let session = Session::read(was.reveal())?;
        Some((view.github().clone(), was, session))
    });
    if let Some((github, was, session)) = due {
        let renewed = renews(&gateway, &github, was, session).await;
        tried(&gateway);
        renewed?;
    }
    Ok(Next::Usual)
}

fn tried(gateway: &Gateway) {
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().sign_ins.tried_ms = Some(now_ms());
    });
}

async fn renews(
    gateway: &Gateway,
    github: &GitHub,
    was: Secret,
    mut session: Session,
) -> Result<()> {
    match github.renew(&mut session).await {
        Ok(()) => {}
        Err(Trouble::SignedOut(_)) => session.end(),
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't renew the GitHub sign-in");
            return Err(error.into());
        }
    }
    let is = Secret::new(session.kept());
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().sign_ins.unsaved = Some(Unsaved { was, is });
    });
    keep_unsaved(gateway)
}

pub fn keep_unsaved(gateway: &Gateway) -> Result<()> {
    gateway.with(|core| {
        let unsaved = core.view().mine::<State>().sign_ins.unsaved.clone();
        let Some(Unsaved { was, is }) = unsaved else {
            return Ok(());
        };
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let secrets = step.secrets();
            if secrets.get(&GITHUB) == Some(&was) {
                secrets.renew(&GITHUB.to_string(), is.reveal().to_owned());
            }
            Ok(())
        });
        if let Err(error) = &saved {
            meh_telemetry::report!(error, "couldn't save the GitHub sign-in");
        } else {
            core.view().mine_mut::<State>().sign_ins.unsaved = None;
        }
        saved
    })
}

pub async fn renew_now(gateway: &Gateway) {
    let asked = gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().sign_ins.tried_ms = None;
        wants(&mut view);
        view.work(|work| work.now(&key(), now_ms()))
    });
    let _ = asked.ends().await;
}
