use super::{super::State, openai::Session, renewing::is_in_use};
use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::{
            secrets::EndingId,
            work::{Did, Every, Failed, Job, Next},
        },
    },
    now_ms,
    secrets::is_chatgpt,
};
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
};
use std::time::Duration;

const GIVES_UP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const LONGEST: Duration = Duration::from_secs(2 * 60);
const HOURLY: Option<Duration> = Some(Duration::from_secs(60 * 60));
const EVERY: Every = Every {
    open: HOURLY,
    closed: HOURLY,
};

pub(super) fn want(view: &mut View) {
    let all = view.secrets().to_end().iter();
    let its = all.filter(|(_, its)| is_chatgpt(&its.name));
    let jobs = its.map(|(id, _)| Job {
        key: Key::new(Kind::EndingSignIns, id.to_string()),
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
        let openai = view.mine::<State>().chatgpt.openai.clone();
        let session = Session::read(its.value.reveal());
        let session = session.filter(|session| !is_in_use(&view, &session.id));
        Some((id, its.since_ms, session, openai))
    });
    let Some((id, since_ms, session, openai)) = found else {
        return Ok(Next::Never);
    };
    let age = now_ms().saturating_sub(since_ms);
    let is_too_old = age > GIVES_UP_AFTER.as_millis() as u64;
    if let Some(session) = session.filter(|_| !is_too_old)
        && let Err(error) = openai.revoke(&session).await
    {
        tracing::warn!("exception.message" = %error, "couldn't end a ChatGPT sign-in");
        return Err(Failed::from(Failure::from(error.to_string())));
    }
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().has_ended(id);
            Ok(())
        })
    })?;
    Ok(Next::Never)
}
