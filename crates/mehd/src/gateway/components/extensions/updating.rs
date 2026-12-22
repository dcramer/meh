use super::{
    State,
    keeping::keep_offered,
    newer_commands,
    offers::{Offer, yours},
};
use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While,
        base::work::{Asking, Did, Every, Job, Next},
    },
    now_ms,
};
use meh_link::{
    api::{
        extensions::Yours,
        work::{Key, Kind},
    },
    release::Version,
    shared::{self, Whose},
};
use meh_proto::extension::{Kept, Service};
use std::time::Duration;

const AGAIN: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);

pub(super) fn due(state: &State, settings: &shared::State, own: Version) -> Vec<Offer> {
    if settings.no_updates {
        return vec![];
    }
    let is_due = |offer: &&Offer| match yours(state, settings, offer, own) {
        Yours::Older { .. } => true,
        Yours::Current => {
            let kept = settings.extensions.get(&offer.id);
            kept.is_some_and(|kept| kept.release.is_none())
        }
        Yours::Nothing | Yours::Own | Yours::Unknown => false,
    };
    state.offered.iter().filter(is_due).cloned().collect()
}

pub fn put_in(step: &mut Step) -> Result<()> {
    let unread = step.unread();
    let is_read = |offer: &Offer| {
        let whose = offer.id.parse().map(Whose::Extension);
        !whose.is_ok_and(|whose| unread.contains(&whose))
    };
    let mut to_put_in = to_put_in(step.mine(), step.settings(), Version::own());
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

struct Server {
    of: String,
    service: Option<Service>,
    has_program: bool,
}

fn without_their_server(state: &State, settings: &shared::State) -> Vec<Server> {
    let servers = settings.extensions.iter().filter_map(|(id, kept)| {
        let its = Kept::without_files(state.packages.get(&kept.mark)?);
        let (service, has_program) = (its.service, its.has_program);
        let is_known = (&kept.service, kept.has_program) == (&service, has_program);
        (!is_known).then(|| Server {
            of: id.clone(),
            service,
            has_program,
        })
    });
    servers.collect()
}

pub(super) fn is_all_there(view: &View) -> bool {
    let (state, settings, own) = (view.mine(), &view.index().state, Version::own());
    due(state, settings, own).is_empty() && without_their_server(state, settings).is_empty()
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

pub fn look_now(view: &mut View) -> Vec<Asking> {
    let mut asked = newer_commands::look_now(view);
    if !is_all_there(view) {
        let update = Key::new(Kind::ExtensionUpdates, "");
        asked.push(view.work(|work| work.now(&update, now_ms())));
    }
    asked
}

async fn update(gateway: Gateway, _: String) -> Did {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let due = due(step.mine(), step.settings(), Version::own());
            due.iter().try_for_each(|offer| keep_offered(step, offer))?;
            let servers = without_their_server(step.mine(), step.settings());
            step.edit(|state| {
                for server in servers {
                    if let Some(kept) = state.extensions.get_mut(&server.of) {
                        (kept.service, kept.has_program) = (server.service, server.has_program);
                    }
                }
                Ok(())
            })
        })
    })?;
    Ok(Next::Never)
}
