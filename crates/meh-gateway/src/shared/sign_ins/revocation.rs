use super::{
    AT_MOST, EVERY, State, held,
    oauth_apps::Ends,
    pending_exchanges,
    pending_saves::save,
    refresh::renews,
    service::{Ended, Services, Session},
};
use crate::{
    Gateway, Keep, Result, View, While,
    base::{
        secrets::{Ending, EndingId, Secret, Secrets},
        work::{Did, Failed, Job, Next},
    },
    now_ms,
};
use meh_daemon_common::secrets::whose_sign_in;
use meh_link::shared::ToolOwner;
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    rpc::RpcError,
};
use std::time::Duration;

const GIVES_UP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

pub(super) fn key(id: EndingId) -> JobKey {
    JobKey::new(JobKind::EndingSignIns, id.to_string())
}

pub(super) fn still_live(secrets: &Secrets, now: u64) -> impl Iterator<Item = ToolOwner> {
    secrets.to_end().values().filter_map(move |its| {
        Session::read(its.value.reveal())?.still_open(now)?;
        whose_sign_in(&its.name)
    })
}

pub(super) fn want(view: &mut View) {
    let all = view.secrets().to_end().iter();
    let its = all.filter(|(_, its)| whose_sign_in(&its.name).is_some());
    let jobs = its.map(|(id, _)| Job {
        key: key(*id),
        every: EVERY,
        last_ms: None,
        limit: AT_MOST,
        is_shown: false,
    });
    let jobs: Vec<_> = jobs.collect();
    view.work(|work| jobs.into_iter().for_each(|job| work.want(job, ends)));
}

async fn ends(gateway: Gateway, which: String) -> Did {
    let found = which.parse().ok().and_then(|id| {
        let (whose, _) = to_end(&gateway, id)?;
        Some((id, whose))
    });
    let Some((id, whose)) = found else {
        return Ok(Next::Never);
    };
    let services = gateway.with(|core| core.view().mine::<State>().services.clone());
    let _alone = services.ends_one(whose).await;
    save(&gateway, whose, None)?;
    let Some((_, its)) = to_end(&gateway, id) else {
        return Ok(Next::Never);
    };
    let now = now_ms();
    let session = Session::read(its.value.reveal());
    let still_open = session.and_then(|session| {
        let open = session.still_open(now)?;
        Some((session, open))
    });
    let is_too_old = now.saturating_sub(its.since_ms) > GIVES_UP_AFTER.as_millis() as u64;
    let left = match still_open {
        None => None,
        Some((_, open)) if is_too_old => Some(open),
        Some((session, open)) => match revokes(&gateway, whose, its.value, session).await {
            Ok(Ended::There) => None,
            Ok(Ended::OnlyHere) => Some(open),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't end a sign-in");
                return Err(Failed::from(RpcError::from(error.to_string())));
            }
        },
    };
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().has_ended(id);
            match left {
                Some(open) => pending_exchanges::is_left(step, whose, open.until_ms),
                None => Ok(()),
            }
        })
    })?;
    Ok(Next::Never)
}

fn to_end(gateway: &Gateway, id: EndingId) -> Option<(ToolOwner, Ending)> {
    gateway.with(|core| {
        let its = core.view().secrets().to_end().get(&id)?.clone();
        Some((whose_sign_in(&its.name)?, its))
    })
}

async fn revokes(gateway: &Gateway, whose: ToolOwner, was: Secret, it: Session) -> Result<Ended> {
    let services = gateway.with(|core| core.view().mine::<State>().services.clone());
    let session = match services.is_renewed_to_end(whose, &it) {
        true => renews(gateway, whose, was, it).await?,
        false => it,
    };
    let has_a_newer_one = gateway.with(|core| held(core.view().secrets(), whose).is_some());
    let ends = match has_a_newer_one {
        true => Ends::OnlyIt,
        false => Ends::All,
    };
    ends_alone(gateway, &services, whose, &session, ends).await
}

pub(super) async fn ends_alone(
    gateway: &Gateway,
    services: &Services,
    whose: ToolOwner,
    session: &Session,
    ends: Ends,
) -> Result<Ended> {
    let _nobody_gets_one = services.ends_a_shared_one(session.shared_at()).await;
    let mut session = session.clone();
    let would_end_another = gateway.with(|core| {
        let view = core.view();
        let network = view.mine::<State>().network(whose, &session.server);
        session.network = network.or(session.network);
        let mut others = view.secrets().sign_ins();
        others.any(|other| {
            let other = Session::read(other.reveal());
            other.is_some_and(|other| other.could_end_with(&session, now_ms()))
        })
    });
    if would_end_another {
        return Ok(Ended::OnlyHere);
    }
    Ok(services.revoke(whose, &session, ends).await?)
}
