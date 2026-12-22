mod ages;
mod fetching;
mod handing;
mod joining;
mod newest_agents;
mod requests;
mod sending;
mod sets;
mod underway;

use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While,
        base::{
            Tx,
            kept::{KeptKind, keep, kept},
        },
        shared::finished::Finished,
    },
    install::Sources,
    now_ms,
    update::{Updates as Itself, takes_own},
};
use ages::Ages;
use fetching::Fetches;
use handing::{Fleet, Handed};
use meh_link::{
    api::{Index, News, WorkerInfo, order, updates::NewerBuild},
    release::{Channel, Version},
    shared,
};
use meh_proto::{id::DeviceId, profile::Harness};
use newest_agents::NewestAgents;
use sets::Sets;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Notify;
use underway::Following;

use ages::is_current;
pub use ages::{is_outdated, who_is_outdated};
pub use newest_agents::{check_all as check_agents, file as agent_file, follow};
pub use requests::{look_for_release, routes};
pub use sending::{hand_out, handed_out};

const MOST_FINISHED: usize = 500;

pub struct State {
    itself: Itself,
    starts_on: Channel,
    sets: Sets,
    handed: BTreeMap<DeviceId, Handed>,
    ages: Ages,
    agents: NewestAgents,
    is_proven: bool,
    fetches: Fetches,
    notice: Option<String>,
    following: Following,
    finished: Vec<Finished>,
    is_failing: bool,
    changed: Arc<Notify>,
}

pub fn folder(home: &Path) -> PathBuf {
    home.join("builds")
}

pub fn load(tx: &Tx, home: &Path, agents: Sources) -> Result<State> {
    Ok(State {
        itself: Itself::default(),
        starts_on: match takes_own(home).exists() {
            true => Channel::Dev,
            false => Channel::built_for(),
        },
        sets: Sets::load(tx, folder(home))?,
        handed: kept(tx, KeptKind::Handed)?,
        ages: Ages::load(tx, &Version::own(), now_ms())?,
        agents: NewestAgents::from(agents),
        is_proven: false,
        fetches: Fetches::default(),
        notice: None,
        following: Following::default(),
        finished: vec![],
        is_failing: false,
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
            channel: channel_of(&index.state),
            is_proven: self.is_proven,
            offered: self.itself.offered(channel_of(&index.state)),
            running: self.sets.running.as_ref(),
            coming: self.sets.coming.as_ref(),
            handed: &self.handed,
            sending: self.sets.sending,
            arriving: self.sets.arriving(),
            turned_down: self.sets.turned_down.as_ref(),
            now: now_ms(),
        }
    }
}

pub fn channel_of(state: &shared::State) -> Channel {
    state.channel.unwrap_or_else(Channel::built_for)
}

fn fleet<'a>(view: &'a View) -> Fleet<'a> {
    view.mine::<State>().fleet(view.index(), view.own())
}

fn newer(view: &View) -> Option<NewerBuild> {
    if channel_of(&view.index().state) != Channel::Dev {
        return None;
    }
    let own = view.index().workers.get(&view.own())?;
    let itself = &view.mine::<State>().itself;
    itself.newer_than(own.update.number()?)
}

pub fn show(view: &mut View) {
    let (updates, newer) = (fleet(view).states(), newer(view));
    let has_nightlies = view.mine::<State>().itself.has_nightlies();
    let mut following = std::mem::take(&mut view.mine_mut::<State>().following);
    let (underway, finished) = following.follow(view.index(), &updates, now_ms());
    let state = view.mine_mut::<State>();
    state.following = following;
    state.finished.extend(finished);
    let too_many = state.finished.len().saturating_sub(MOST_FINISHED);
    state.finished.drain(..too_many);
    let index = view.index();
    let is_same = index.updates.as_ref() == Some(&updates)
        && index.underway == underway
        && index.newer == newer
        && index.has_nightlies == has_nightlies;
    if !is_same {
        view.show(News::Updates {
            updates,
            underway,
            newer,
            has_nightlies,
        });
    }
}

pub fn finished(view: &View) -> Vec<Finished> {
    view.mine::<State>().finished.clone()
}

pub fn were_logged(view: &mut View) {
    view.mine_mut::<State>().finished.clear();
}

pub fn starts_to_fail(view: &mut View, is_failing: bool) -> bool {
    let was_failing = std::mem::replace(&mut view.mine_mut::<State>().is_failing, is_failing);
    is_failing && !was_failing
}

pub fn changed(view: &mut View) {
    let channel = channel_of(&view.index().state);
    view.mine::<State>().itself.follows(channel);
    fetching::follow(view);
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
        keep(step.tx(), KeptKind::Handed, &device, Some(&handed))?;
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
    if worker == step.own() {
        sets::settle(step, info)?;
    }
    is_current(step, worker, info)
}

pub fn forget_device(step: &mut Step, gone: DeviceId) -> Result<()> {
    keep(step.tx(), KeptKind::Handed, &gone, None::<&Handed>)?;
    step.change(move |state: &mut State| {
        state.handed.remove(&gone);
        state.ages.forget(gone);
    });
    Ok(())
}

pub fn could_go_on(view: &View, elsewhere: DeviceId) -> bool {
    fleet(view).could_go_on(elsewhere)
}

pub fn connected(view: &mut View, worker: DeviceId) {
    if let Some(notice) = view.mine::<State>().notice.clone() {
        view.send(worker, order::Notice { notice });
    }
    newest_agents::tell(view, worker);
}

pub fn has_updates(gateway: &Gateway, itself: Itself) {
    gateway.with(|core| core.view().mine_mut::<State>().itself = itself);
}

pub fn picks_a_channel(step: &mut Step) -> Result<()> {
    let its = step.mine::<State>().starts_on;
    step.edit(|state| {
        state.channel.get_or_insert(its);
        Ok(())
    })
}

pub fn is_proven(gateway: &Gateway) {
    gateway.with(|core| {
        core.view().mine_mut::<State>().is_proven = true;
        if let Err(error) = core.save(While::ItsTheGateway, Keep::ForSure, sets::settle_itself) {
            meh_telemetry::report!(error, "couldn't save which build the gateway runs");
        }
        changed(&mut core.view());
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

pub fn follow_nightlies(gateway: &Gateway) {
    gateway.with(|core| changed(&mut core.view()));
}

pub fn hold_agents_back(gateway: &Gateway, most: BTreeMap<Harness, Version>) {
    gateway.with(|core| newest_agents::hold_back(&mut core.view(), most));
}
