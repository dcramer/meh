mod ages;
mod builds;
mod handing;
mod newest_agents;
mod requests;
mod sending;
mod underway;

use crate::{
    gateway::{
        Gateway, Result, Step, View,
        base::{
            Tx,
            db::{keep, kept_or_dropped},
        },
    },
    install::Sources,
    now_ms,
    update::Updates as Itself,
};
use ages::Ages;
use builds::Builds;
use handing::{Fleet, Handed};
use meh_link::{
    api::{Index, News, WorkerInfo, order, updates::Updates},
    release::Version,
};
use meh_proto::{id::DeviceId, profile::Harness};
use newest_agents::NewestAgents;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Notify;
use underway::Following;

use ages::is_current;
pub use ages::{is_outdated, who_is_outdated};
pub use newest_agents::follow;
pub use requests::routes;
pub use sending::{hand_out, handed_out};

const HANDED: &str = "handed";

pub struct State {
    itself: Itself,
    builds: Builds,
    handed: BTreeMap<DeviceId, Handed>,
    ages: Ages,
    agents: NewestAgents,
    is_proven: bool,
    offers_release: bool,
    notice: Option<String>,
    following: Following,
    changed: Arc<Notify>,
}

pub fn folder(home: &Path) -> PathBuf {
    home.join("builds")
}

pub fn load(tx: &Tx, home: &Path, agents: Sources) -> Result<State> {
    Ok(State {
        itself: Itself::default(),
        builds: Builds::load(tx, folder(home))?,
        handed: kept_or_dropped(tx, HANDED)?,
        ages: Ages::load(tx, &Version::own(), now_ms())?,
        agents: NewestAgents::from(agents),
        is_proven: false,
        offers_release: false,
        notice: None,
        following: Following::default(),
        changed: Arc::default(),
    })
}

impl State {
    #[cfg(test)]
    pub fn handed(&self) -> String {
        format!("{:?}", self.handed)
    }

    fn fleet<'a>(&'a self, index: &'a Index, gateway: DeviceId) -> Fleet<'a> {
        Fleet {
            index,
            gateway,
            is_proven: self.is_proven,
            kept: self.builds.on_offer(&self.itself),
            handed: &self.handed,
            sending: self.builds.sending,
            arriving: self.builds.arriving(),
            turned_down: self.builds.turned_down(&self.itself),
            now: now_ms(),
        }
    }
}

fn fleet<'a>(view: &'a View) -> Fleet<'a> {
    view.mine::<State>().fleet(view.index(), view.own())
}

fn states(view: &View) -> Updates {
    fleet(view).states()
}

pub fn show(view: &mut View) {
    let updates = states(view);
    let mut following = std::mem::take(&mut view.mine_mut::<State>().following);
    let underway = following.follow(view.index(), &updates, view.own(), now_ms());
    view.mine_mut::<State>().following = following;
    let index = view.index();
    if index.updates.as_ref() != Some(&updates) || index.underway != underway {
        view.show(News::Updates { updates, underway });
    }
}

pub fn changed(view: &mut View) {
    show(view);
    view.mine::<State>().changed.notify_one();
}

fn with_change(before: Option<&Handed>, change: impl FnOnce(&mut Handed)) -> Option<Handed> {
    let mut handed = before.cloned().unwrap_or_default();
    change(&mut handed);
    (before != Some(&handed)).then_some(handed)
}

fn put_handed(step: &mut Step, device: DeviceId, change: impl FnOnce(&mut Handed)) -> Result<()> {
    if !step.settings().devices.contains_key(&device) {
        return Ok(());
    }
    let before = step.mine::<State>().handed.get(&device);
    if let Some(handed) = with_change(before, change) {
        keep(step.tx(), HANDED, &device, Some(&handed))?;
        step.change(move |state: &mut State| drop(state.handed.insert(device, handed)));
    }
    Ok(())
}

fn remember(view: &mut View, device: DeviceId, change: impl FnOnce(&mut Handed)) {
    let handed = &mut view.mine_mut::<State>().handed;
    if let Some(changed) = with_change(handed.get(&device), change) {
        handed.insert(device, changed);
    }
}

pub fn heard(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    let now = step.now_ms();
    put_handed(step, worker, |handed| handed.heard(info, now))?;
    is_current(step, worker, &info.update.release)
}

pub fn forget_device(step: &mut Step, gone: DeviceId) -> Result<()> {
    keep(step.tx(), HANDED, &gone, None::<&Handed>)?;
    step.change(move |state: &mut State| {
        state.handed.remove(&gone);
        state.ages.forget(gone);
    });
    Ok(())
}

pub fn connected(view: &mut View, worker: DeviceId) {
    let state = view.mine::<State>();
    let (notice, offers_release) = (state.notice.clone(), state.offers_release);
    if let Some(notice) = notice {
        view.send(worker, order::Notice { notice });
    }
    newest_agents::tell(view, worker);
    if offers_release {
        view.send(worker, own_release());
    }
}

fn own_release() -> order::Release {
    let release = Version::own().to_string();
    order::Release { release }
}

pub fn has_updates(gateway: &Gateway, itself: Itself) {
    gateway.with(|core| core.view().mine_mut::<State>().itself = itself);
}

pub fn is_proven(gateway: &Gateway) {
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().is_proven = true;
        changed(&mut view);
    });
}

pub fn pass_on(gateway: &Gateway, notice: String) {
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().notice = Some(notice.clone());
        changed(&mut view);
        for worker in view.linked() {
            let notice = notice.clone();
            view.send(worker, order::Notice { notice });
        }
    });
}

pub fn offer_release(gateway: &Gateway) {
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().offers_release = true;
        for worker in view.linked() {
            view.send(worker, own_release());
        }
    });
}

pub fn hold_agents_back(gateway: &Gateway, most: BTreeMap<Harness, Version>) {
    gateway.with(|core| newest_agents::hold_back(&mut core.view(), most));
}
