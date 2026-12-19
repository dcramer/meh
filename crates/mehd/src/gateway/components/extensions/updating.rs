use super::{
    State,
    keeping::keep_offered,
    offers::{Offer, yours},
};
use crate::gateway::{
    Gateway, Keep, View, While,
    base::work::{Did, Every, Job, Next},
};
use meh_link::{
    api::{
        extensions::Yours,
        work::{Key, Kind},
    },
    release::Version,
    shared,
};
use std::time::Duration;

const AGAIN: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);

pub(super) fn due(state: &State, settings: &shared::State, own: Version) -> Vec<Offer> {
    if settings.no_updates {
        return vec![];
    }
    let is_due = |offer: &&Offer| match yours(state, settings, offer, own) {
        Yours::Older { wants_more } => !wants_more,
        Yours::Current => {
            let kept = settings.extensions.get(&offer.id);
            kept.is_some_and(|kept| kept.release.is_none())
        }
        Yours::Nothing | Yours::Own | Yours::Unknown => false,
    };
    state.offered.iter().filter(is_due).cloned().collect()
}

pub fn follow(view: &mut View) {
    if due(view.mine(), &view.index().state, Version::own()).is_empty() {
        return;
    }
    let job = Job {
        key: Key::new(Kind::ExtensionUpdates, ""),
        every: Every {
            open: Some(AGAIN),
            closed: Some(AGAIN),
        },
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, update));
}

async fn update(gateway: Gateway, _: String) -> Did {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let due = due(step.mine(), step.settings(), Version::own());
            due.iter().try_for_each(|offer| keep_offered(step, offer))
        })
    })?;
    Ok(Next::Never)
}
