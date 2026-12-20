use super::{State, are_shown, held, renewing, service::Session, still_open};
use crate::gateway::{
    Gateway, Keep, Result, Step, View, While,
    base::secrets::{Secret, SecretId},
};
use meh_link::shared::Whose;
use std::collections::BTreeMap;

pub(super) type All = BTreeMap<Whose, Vec<Unsaved>>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Unsaved {
    pub(super) was: Option<Secret>,
    pub(super) is: Option<Secret>,
    pub(super) exchange: u64,
}

pub(super) fn still_live(view: &View, now: u64) -> impl Iterator<Item = Whose> {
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

fn keeps(step: &mut Step, whose: Whose, it: &Unsaved) -> Result<()> {
    let id = SecretId::SignIn { whose };
    let secrets = step.secrets();
    let is_yours = it.was.is_some() && secrets.get(&id) == it.was.as_ref();
    match it.is.as_ref().map(|is| is.reveal().to_owned()) {
        Some(is) if is_yours => secrets.renew(&id.to_string(), is),
        Some(is) => drop(secrets.must_end(&id, is)),
        None => {}
    }
    still_open::has_exchanged(step, it.exchange, true)
}

pub(super) fn save(gateway: &Gateway, whose: Whose, new: Option<Unsaved>) -> Result<()> {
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
            renewing::saves_soon(&mut view, whose);
        }
        saved
    });
    are_shown(gateway);
    saved
}

pub(super) fn has_ended(gateway: &Gateway, whose: Whose, exchange: u64) {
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
