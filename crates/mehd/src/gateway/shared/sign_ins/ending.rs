use super::{
    EVERY, State,
    built_in::Ends,
    held,
    service::{Ended, Session},
    still_open,
};
use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::{
            secrets::{EndingId, Secrets},
            work::{Did, Failed, Job, Next},
        },
    },
    now_ms,
    secrets::whose_sign_in,
};
use meh_link::shared::Whose;
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
};
use std::time::Duration;

const GIVES_UP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const LONGEST: Duration = Duration::from_secs(60);

pub(super) fn key(id: EndingId) -> Key {
    Key::new(Kind::EndingSignIns, id.to_string())
}

pub(super) fn still_live(secrets: &Secrets, now: u64) -> impl Iterator<Item = Whose> {
    secrets.to_end().values().filter_map(move |its| {
        Session::read(its.value.reveal())?.still_open(now)?;
        whose_sign_in(&its.name)
    })
}

fn may_have_a_newer_one(view: &View, whose: Whose) -> bool {
    let mine = view.mine::<State>();
    let is_signed_in = held(view.secrets(), whose).is_some();
    is_signed_in || mine.begun.keys().any(|(its, _)| *its == whose) || mine.exchanges.has(whose)
}

pub(super) fn want(view: &mut View) {
    let all = view.secrets().to_end().iter();
    let its = all.filter(|(_, its)| whose_sign_in(&its.name).is_some());
    let jobs = its.map(|(id, _)| Job {
        key: key(*id),
        every: EVERY,
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    });
    let jobs: Vec<_> = jobs.collect();
    view.work(|work| jobs.into_iter().for_each(|job| work.want(job, ends)));
}

async fn ends(gateway: Gateway, which: String) -> Did {
    let found = gateway.with(|core| {
        let view = core.view();
        let id: EndingId = which.parse().ok()?;
        let its = view.secrets().to_end().get(&id)?.clone();
        let whose = whose_sign_in(&its.name)?;
        let services = view.mine::<State>().services.clone();
        let ends = match may_have_a_newer_one(&view, whose) {
            true => Ends::OnlyIt,
            false => Ends::All,
        };
        Some((id, its, whose, services, ends))
    });
    let Some((id, its, whose, services, ends)) = found else {
        return Ok(Next::Never);
    };
    let now = now_ms();
    let session = Session::read(its.value.reveal());
    let still_open = session
        .as_ref()
        .and_then(|session| Some((session, session.still_open(now)?)));
    let is_too_old = now.saturating_sub(its.since_ms) > GIVES_UP_AFTER.as_millis() as u64;
    let left = match still_open {
        None => None,
        Some((_, open)) if is_too_old => Some(open),
        Some((session, open)) => match services.revoke(whose, session, ends).await {
            Ok(Ended::There) => None,
            Ok(Ended::OnlyHere) => Some(open),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't end a sign-in");
                return Err(Failed::from(Failure::from(error.to_string())));
            }
        },
    };
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().has_ended(id);
            match left {
                Some(open) => still_open::is_left(step, whose, open.until_ms),
                None => Ok(()),
            }
        })
    })?;
    Ok(Next::Never)
}
