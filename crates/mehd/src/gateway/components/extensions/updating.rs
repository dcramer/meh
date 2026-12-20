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
use meh_proto::extension::Service;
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

fn to_put_in(state: &State, settings: &shared::State, own: Version) -> Vec<Offer> {
    let is_due = |offer: &&Offer| {
        let kept = settings.extensions.get(&offer.id);
        kept.is_none_or(|kept| {
            let from = kept.release.as_ref().and_then(|from| from.parse().ok());
            kept.mark != offer.mark && from.is_none_or(|from: Version| from <= own)
        })
    };
    state.shipped.iter().filter(is_due).cloned().collect()
}

fn without_their_server(state: &State, settings: &shared::State) -> Vec<(String, Service)> {
    let servers = settings.extensions.iter().filter_map(|(id, kept)| {
        let package = state.packages.get(&kept.mark)?;
        let service = package.service().ok().flatten()?;
        (kept.service.as_ref() != Some(&service)).then(|| (id.clone(), service))
    });
    servers.collect()
}

pub(super) fn is_all_there(view: &View) -> bool {
    let (state, settings, own) = (view.mine(), &view.index().state, Version::own());
    due(state, settings, own).is_empty()
        && (view.has_unread_extensions() || to_put_in(state, settings, own).is_empty())
        && without_their_server(state, settings).is_empty()
}

pub fn follow(view: &mut View) {
    if is_all_there(view) {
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
            let mut due = due(step.mine(), step.settings(), Version::own());
            if !step.has_unread_extensions() {
                due.extend(to_put_in(step.mine(), step.settings(), Version::own()));
            }
            due.iter().try_for_each(|offer| keep_offered(step, offer))?;
            let servers = without_their_server(step.mine(), step.settings());
            step.edit(|state| {
                for (id, service) in servers {
                    if let Some(kept) = state.extensions.get_mut(&id) {
                        kept.service = Some(service);
                    }
                }
                Ok(())
            })
        })
    })?;
    Ok(Next::Never)
}
