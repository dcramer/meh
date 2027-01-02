use super::{
    State,
    catalog::{Offer, offered, yours},
    repositories,
    storage::keep_offered,
};
use crate::{
    Gateway, Keep, Result, Step, View, While,
    base::work::{Asking, Did, Every, Job, Next},
    now_ms,
};
use meh_link::{
    api::{
        background_jobs::{JobKey, JobKind},
        extensions::Yours,
    },
    release::Version,
    shared::{self, ToolOwner},
};
use meh_proto::extension::{API, InstalledExtension};
use std::time::Duration;

const AGAIN: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);

pub(super) fn due(state: &State, settings: &shared::State) -> Vec<Offer> {
    let is_due = |offer: &Offer| {
        let kept = settings.extensions.get(&offer.id);
        let works = kept.is_some_and(|kept| !kept.is_for_an_older_meh());
        let yours = yours(state, settings, offer, Version::own());
        matches!(yours, Yours::Older { .. }) && !(settings.no_updates && works)
    };
    let from_meh = offered(state, settings).filter(is_due);
    match settings.no_updates {
        true => from_meh.collect(),
        false => from_meh.chain(repositories::due(state, settings)).collect(),
    }
}

pub fn put_in(step: &mut Step) -> Result<()> {
    let unread = step.unread();
    let is_read = |offer: &Offer| {
        let whose = offer.id.parse().map(ToolOwner::Extension);
        !whose.is_ok_and(|whose| unread.contains(&whose))
    };
    let mut to_put_in = to_put_in(step.mine(), step.settings());
    to_put_in.retain(is_read);
    let mut to_put_in = to_put_in.iter();
    to_put_in.try_for_each(|offer| keep_offered(step, offer))
}

pub fn forget_what_acts_while_off(step: &mut Step) -> Result<()> {
    let now_ms = step.now_ms();
    step.edit(|state| {
        state.forget_what_acts_while_off(now_ms);
        Ok(())
    })
}

fn to_put_in(state: &State, settings: &shared::State) -> Vec<Offer> {
    let is_due = |offer: &&Offer| {
        let kept = settings.extensions.get(&offer.id);
        kept.is_none_or(|kept| {
            let from = kept.release.as_ref().and_then(|from| from.parse().ok());
            let is_lost = !kept.is_known_to(API);
            let is_older = from.is_none_or(|from: Version| from <= Version::own());
            kept.mark != offer.mark && (is_older || is_lost)
        })
    };
    state.shipped.iter().filter(is_due).cloned().collect()
}

fn without_their_server(
    state: &State,
    settings: &shared::State,
) -> Vec<(String, InstalledExtension)> {
    let servers = settings.extensions.iter().filter_map(|(id, kept)| {
        let now = state.packages.get(&kept.mark)?.kept.clone();
        (!kept.has_the_server_of(&now)).then(|| (id.clone(), now))
    });
    servers.collect()
}

pub(super) fn is_all_there(view: &View) -> bool {
    let (state, settings) = (view.mine(), &view.index().state);
    due(state, settings).is_empty() && without_their_server(state, settings).is_empty()
}

pub fn follow(view: &mut View) {
    if is_all_there(view) {
        return;
    }
    let job = Job {
        key: JobKey::new(JobKind::ExtensionUpdates, ""),
        every: Every::always(AGAIN),
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, update));
}

pub fn look_now(view: &mut View) -> Option<Asking> {
    if is_all_there(view) {
        return None;
    }
    let update = JobKey::new(JobKind::ExtensionUpdates, "");
    Some(view.work(|work| work.now(&update, now_ms())))
}

async fn update(gateway: Gateway, _: String) -> Did {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let due = due(step.mine(), step.settings());
            due.iter().try_for_each(|offer| keep_offered(step, offer))?;
            let servers = without_their_server(step.mine(), step.settings());
            step.edit(|state| {
                for (id, now) in servers {
                    if let Some(kept) = state.extensions.get_mut(&id) {
                        kept.takes_the_server_of(now);
                    }
                }
                Ok(())
            })
        })
    })?;
    Ok(Next::Never)
}
