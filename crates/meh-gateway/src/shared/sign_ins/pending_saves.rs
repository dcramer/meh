use super::{
    State, are_shown, auth_feedback, decides_network, held, pending_exchanges, refresh,
    service::Session,
};
use crate::{
    Gateway, Keep, Result, Step, View, While,
    base::secrets::{Secret, SecretId},
};
use meh_link::shared::ToolOwner;
use std::collections::BTreeMap;

pub(super) type All = BTreeMap<ToolOwner, Vec<Unsaved>>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Unsaved {
    pub(super) was: Option<Secret>,
    pub(super) is: Option<Secret>,
    pub(super) exchange: u64,
}

pub(super) fn still_live(view: &View, now: u64) -> impl Iterator<Item = ToolOwner> {
    let all = view.mine::<State>().unsaved.iter();
    all.filter_map(move |(whose, its)| {
        let kept = held(view.secrets(), *whose).map(|(kept, _)| kept);
        let ends = |it: &&Unsaved| it.was.is_none() || it.was != kept;
        let is_live = |it: &Unsaved| {
            let session = it.is.as_ref().and_then(|is| Session::read(is.reveal()));
            session.is_some_and(|its| its.still_open(now).is_some())
        };
        its.iter().filter(ends).any(is_live).then_some(*whose)
    })
}

fn keeps(step: &mut Step, whose: ToolOwner, it: &Unsaved) -> Result<()> {
    let id = SecretId::SignIn { whose };
    let secrets = step.secrets();
    let is_yours = it.was.is_some() && secrets.get(&id) == it.was.as_ref();
    let to_end = it.was.as_ref().and_then(|was| secrets.to_end_with(was));
    let read = |it: &Option<Secret>| it.as_ref().and_then(|it| Session::read(it.reveal()));
    let (had, has) = (read(&it.was), read(&it.is));
    let has_ended = has.as_ref().is_some_and(Session::has_ended);
    let access = |its: &Option<Session>| its.as_ref()?.access().map(str::to_owned);
    let has_another = access(&has).is_some() && access(&has) != access(&had);
    let learned = has.as_ref().map(|its| (its.server.clone(), its.network));
    let same = had
        .zip(has)
        .and_then(|(had, has)| has.is_of_the_same_user(&had));
    let is_somebody_elses = same == Some(false);
    match it.is.as_ref().map(|is| is.reveal().to_owned()) {
        Some(is) if is_yours => secrets.renew(&id.to_string(), is),
        Some(is) => match to_end {
            Some(ending) => secrets.renew_to_end(ending, is),
            None => secrets.must_end(&id, is),
        },
        None => {}
    }
    if let (true, Some(id), Some((server, network))) = (is_yours, whose.connector(), learned) {
        decides_network(step, id, &server, network)?;
    }
    if is_yours && has_another {
        auth_feedback::is_renewed(step, whose);
    }
    if is_yours && has_ended {
        is_over(step, whose)?;
    }
    if is_yours && is_somebody_elses {
        begins_anew(step, whose)?;
    }
    pending_exchanges::has_exchanged(step, it.exchange, true)
}

fn is_over(step: &mut Step, whose: ToolOwner) -> Result<()> {
    step.edit(|state| {
        let its = whose.extension().and_then(|id| state.accounts.get_mut(&id));
        if let Some(its) = its {
            its.is_over = true;
        }
        Ok(())
    })
}

fn begins_anew(step: &mut Step, whose: ToolOwner) -> Result<()> {
    let now = step.now_ms();
    step.edit(|state| {
        let its = whose.extension().and_then(|id| state.accounts.get_mut(&id));
        if let Some(its) = its {
            its.since_ms = now.max(its.since_ms + 1);
        }
        Ok(())
    })
}

pub(super) fn save(gateway: &Gateway, whose: ToolOwner, new: Option<Unsaved>) -> Result<()> {
    let saved = gateway.with(|core| {
        let all = {
            let mut view = core.view();
            let unsaved = &mut view.mine_mut::<State>().unsaved;
            let mut all = unsaved.remove(&whose).unwrap_or_default();
            all.extend(new);
            all
        };
        if all.is_empty() {
            return Ok(());
        }
        let mut saved = Ok(());
        let mut left = vec![];
        for it in all {
            let keeps = |step: &mut Step| keeps(step, whose, &it);
            if let Err(error) = core.save(While::ItsTheGateway, Keep::ForSure, keeps) {
                saved = Err(error);
                left.push(it);
            }
        }
        let mut view = core.view();
        if !left.is_empty() {
            let unsaved = &mut view.mine_mut::<State>().unsaved;
            unsaved.insert(whose, left);
            refresh::saves_soon(&mut view, whose);
        }
        saved
    });
    are_shown(gateway);
    saved
}

pub(super) fn has_ended(gateway: &Gateway, whose: ToolOwner, exchange: u64) {
    gateway.with(|core| {
        let mut view = core.view();
        let unsaved = &mut view.mine_mut::<State>().unsaved;
        let mut its = unsaved.get_mut(&whose).into_iter().flatten();
        if let Some(it) = its.find(|it| it.exchange == exchange) {
            it.is = None;
        }
    });
    are_shown(gateway);
}

pub fn keep_unsaved(gateway: &Gateway) -> Result<()> {
    let all: Vec<_> = gateway.with(|core| {
        let view = core.view();
        let unsaved = view.mine::<State>().unsaved.keys();
        unsaved.copied().collect()
    });
    let saved = all.into_iter().map(|id| save(gateway, id, None));
    saved.fold(Ok(()), Result::and)
}
