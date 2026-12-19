use super::{
    super::{State, follow},
    held, renewing,
    service::Session,
    still_open,
};
use crate::gateway::{
    Gateway, Keep, Result, Step, View, While,
    base::secrets::{Secret, SecretId},
};
use meh_proto::id::ConnectorId;
use std::collections::BTreeMap;

pub(super) type All = BTreeMap<ConnectorId, Vec<Unsaved>>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Unsaved {
    pub(super) was: Option<Secret>,
    pub(super) is: Option<Secret>,
    pub(super) exchange: u64,
}

pub(super) fn still_live(view: &View, now: u64) -> impl Iterator<Item = ConnectorId> {
    let all = view.mine::<State>().sign_ins.unsaved.iter();
    all.filter_map(move |(connector, its)| {
        let kept = held(view.secrets(), *connector).map(|(kept, _)| kept);
        let ends = |it: &&Unsaved| it.was.is_none() || it.was != kept;
        let is_live = |it: &Unsaved| {
            let session = it.is.as_ref().and_then(|is| Session::read(is.reveal()));
            session.is_some_and(|its| its.still_open(now).is_some())
        };
        its.iter().filter(ends).any(is_live).then_some(*connector)
    })
}

fn keeps(step: &mut Step, connector: ConnectorId, it: &Unsaved) -> Result<()> {
    let id = SecretId::SignIn { connector };
    let secrets = step.secrets();
    let is_yours = it.was.is_some() && secrets.get(&id) == it.was.as_ref();
    match it.is.as_ref().map(|is| is.reveal().to_owned()) {
        Some(is) if is_yours => secrets.renew(&id.to_string(), is),
        Some(is) => drop(secrets.must_end(&id, is)),
        None => {}
    }
    still_open::has_exchanged(step, it.exchange, true)
}

pub(super) fn save(gateway: &Gateway, connector: ConnectorId, new: Option<Unsaved>) -> Result<()> {
    gateway.with(|core| {
        let all = {
            let mut view = core.view();
            let unsaved = &mut view.mine_mut::<State>().sign_ins.unsaved;
            let mut all = unsaved.remove(&connector).unwrap_or_default();
            all.extend(new);
            all
        };
        if all.is_empty() {
            return Ok(());
        }
        let mut saved = Ok(());
        let mut left = vec![];
        for it in all {
            let keeps = |step: &mut Step| keeps(step, connector, &it);
            if let Err(error) = core.save(While::ItsTheGateway, Keep::ForSure, keeps) {
                saved = Err(error);
                left.push(it);
            }
        }
        let mut view = core.view();
        if !left.is_empty() {
            let unsaved = &mut view.mine_mut::<State>().sign_ins.unsaved;
            unsaved.insert(connector, left);
            renewing::saves_soon(&mut view, connector);
        }
        follow(&mut view);
        saved
    })
}

pub(super) fn has_ended(gateway: &Gateway, connector: ConnectorId, exchange: u64) {
    gateway.with(|core| {
        let mut view = core.view();
        let unsaved = &mut view.mine_mut::<State>().sign_ins.unsaved;
        let mut its = unsaved.get_mut(&connector).into_iter().flatten();
        if let Some(it) = its.find(|it| it.exchange == exchange) {
            it.is = None;
        }
        follow(&mut view);
    });
}

pub fn keep_unsaved(gateway: &Gateway) -> Result<()> {
    let connectors: Vec<_> = gateway.with(|core| {
        let view = core.view();
        let unsaved = view.mine::<State>().sign_ins.unsaved.keys();
        unsaved.copied().collect()
    });
    let saved = connectors.into_iter().map(|id| save(gateway, id, None));
    saved.fold(Ok(()), Result::and)
}
