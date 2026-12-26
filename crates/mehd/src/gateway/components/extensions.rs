mod drawings;
mod keeping;
mod offers;
mod repositories;
mod requests;
mod shipped;
mod shown;
mod store;
#[cfg(test)]
mod tests;
mod updating;

pub use drawings::sums as drawings;
#[cfg(test)]
pub use keeping::put_files;
pub use keeping::{fit, is_yours, keep_tried};
pub use requests::{files_for_device, routes};
#[cfg(test)]
pub use requests::{get_offers, get_package};
pub use shipped::{App, Apps, comes_with_meh};
pub use shown::{Agreed, asks_of_a_trial};
pub use store::packages_of_their_own;
pub use updating::{forget_what_acts_while_off, put_in};

use crate::gateway::{
    Result, View,
    base::{Tx, work::Asking},
};
use meh_link::{
    api::{Index, News, devices::BEFORE_CLIENTS_SAID},
    place, shared,
};
use meh_proto::{
    extension::{API, Kept, Package, ours_in},
    id::DeviceId,
};
use offers::Offer;
use repositories::Catalogs;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    packages: BTreeMap<String, Loaded>,
    offered: Vec<Offer>,
    shipped: Vec<Offer>,
    catalogs: Catalogs,
}

#[derive(Clone, Debug, PartialEq)]
struct Loaded {
    package: Package,
    kept: Kept,
}

impl Loaded {
    fn of(package: Package) -> Self {
        let package = Package {
            release: None,
            ..package
        };
        let kept = Kept::without_files(&package);
        let package = match package.can_be_sent_whole() {
            true => package,
            false => package.to_be_fetched(),
        };
        Self { package, kept }
    }
}

pub fn load(tx: &Tx, apps: &Apps) -> Result<State> {
    Ok(State {
        packages: store::packages(tx)?,
        catalogs: store::catalogs(tx)?,
        offered: offers::all(),
        shipped: shipped::all(apps),
    })
}

pub fn follow(view: &mut View) {
    updating::follow(view);
    repositories::follow(view);
}

pub fn github_changed(view: &mut View) {
    repositories::look_again(view);
}

pub fn look_now(view: &mut View) -> Vec<Asking> {
    let mut looks = repositories::look_now(view);
    looks.extend(updating::look_now(view));
    looks
}

pub fn show(view: &mut View) {
    let mark = repositories::sum(&view.mine::<State>().catalogs);
    if view.index().extension_catalogs != mark {
        view.show(News::ExtensionCatalogs { mark });
    }
}

pub fn without_those_it_has(state: &mut shared::State) {
    let has = |id: &str| shipped::IN_OLDER_ONES.contains(&id);
    state.extensions.retain(|id, _| !has(id));
}

pub fn as_known_to_a_client(view: &View, state: &mut shared::State, knows: u32) {
    for (id, kept) in &mut state.extensions {
        if kept.is_known_to(knows) {
            continue;
        }
        let package = newest_if_gone(view, id, kept);
        if let Some(older) = package.and_then(|package| known_to(knows, package)) {
            (kept.manifest, kept.mark) = (older.manifest.clone(), older.mark());
        }
    }
}

fn known_to(knows: u32, package: &Package) -> Option<Package> {
    let kept = Kept::without_files(package);
    let is_somebodys = !package.code.is_empty() && package.is_in_the_old_shape();
    if kept.is_known_to(knows) || is_somebodys {
        return None;
    }
    kept.with_files_of(package).as_known_to(knows)?.package()
}

fn as_older_ones_know_it(package: &Package) -> impl Iterator<Item = Package> {
    (BEFORE_CLIENTS_SAID..API).filter_map(|knows| known_to(knows, package))
}

fn mark_of_the_one_kept(view: &View, id: &str, mark: String) -> String {
    let is_older = |package: &Package| {
        let mut older = as_older_ones_know_it(package);
        older.any(|older| older.mark() == mark)
    };
    let kept = view.index().state.extensions.get(id);
    let kept = kept
        .filter(|kept| kept.mark != mark && package(view, id).is_some_and(|its| is_older(&its)));
    kept.map_or(mark.clone(), |kept| kept.mark.clone())
}

fn newest_if_gone<'a>(view: &'a View, id: &str, kept: &mut Kept) -> Option<&'a Package> {
    let packages = &view.mine::<State>().packages;
    if !packages.contains_key(&kept.mark)
        && let Some(newer) = view.index().state.extensions.get(id)
    {
        *kept = newer.clone();
    }
    packages.get(&kept.mark).map(|loaded| &loaded.package)
}

fn as_a_device_knows_it(kept: &Kept, knows: u32) -> Option<Kept> {
    match kept.is_known_to(knows) {
        true => Some(kept.clone()),
        false => kept.as_known_to(knows),
    }
}

pub fn mark_on_a_device(view: &View, id: &str, knows: u32) -> Option<String> {
    let kept = view.index().state.extensions.get(id)?.clone();
    let kept = kept.with_files_of(&package(view, id)?);
    as_a_device_knows_it(&kept, knows).map(|its| its.mark)
}

pub fn without_newer(state: &mut shared::State, knows: u32) {
    let (off, runs_on) = (&mut state.extensions_off, &mut state.runs_on);
    state.extensions.retain(|id, kept| {
        let is_for_agents = kept.is_an_agent() || kept.provider().is_some();
        match as_a_device_knows_it(kept, knows) {
            Some(older) => *kept = older,
            None if is_for_agents => {
                off.remove(id);
                runs_on.remove(id);
                return false;
            }
            None => drop(off.insert(id.clone())),
        }
        true
    });
}

pub fn show_what_needs_newer_meh(view: &mut View, worker: DeviceId) {
    let knows = view.links_as(worker).knows_extensions;
    let index = view.index();
    let all = index.state.extensions.iter();
    let newer = all.filter(|(id, kept)| index.state.has_on(id) && !kept.is_known_to(knows));
    let newer = newer.filter(|(id, _)| !shipped::IN_OLDER_ONES.contains(&id.as_str()));
    let too_new = newer.filter(|(id, _)| mark_on_a_device(view, id, knows).is_none());
    let too_new = too_new.map(|(id, _)| id.clone()).collect();
    let Some(info) = index.workers.get(&worker) else {
        return;
    };
    if info.extensions.needs_newer_meh == too_new {
        return;
    }
    let mut info = Box::new(info.clone());
    info.extensions.needs_newer_meh = too_new;
    view.show(News::Worker { worker, info });
}

pub fn only_the_chosen(state: &mut shared::State, index: &Index, worker: DeviceId) {
    let had_it = |id: &str, kept: &Kept| {
        let info = index.workers.get(&worker);
        let all = info.and_then(|info| info.extensions.checked.as_ref());
        let its = all.and_then(|all| all.get(id));
        its.is_some_and(|its| its.installation == kept.installation)
    };
    let mut threads = index.threads.values();
    let has_threads = threads.any(|listed| listed.worker == worker);
    let not_chosen = place::not_chosen(index, worker).into_iter();
    let not_chosen: Vec<_> = not_chosen
        .filter(|id| state.extensions.contains_key(id))
        .collect();
    for id in not_chosen {
        state.agents_wanted.remove(&id);
        let checks =
            |kept: &Kept| ours_in(&kept.manifest).is_ok_and(|ours| ours.server.has_to_be_checked());
        if let Some(kept) = state.extensions.get_mut(&id)
            && !(has_threads && (had_it(&id, kept) || !checks(kept)))
        {
            *kept = kept.clone().without_program();
        }
        if state.extensions_off.insert(id.clone()) {
            state.off_only_here.insert(id);
        }
    }
}

pub fn package(view: &View, id: &str) -> Option<Package> {
    let kept = view.index().state.extensions.get(id)?;
    let loaded = view.mine::<State>().packages.get(&kept.mark)?;
    Some(loaded.package.clone())
}

pub fn with_files(view: &View, mut state: shared::State) -> shared::State {
    state.extensions.retain(|id, kept| {
        let Some(package) = newest_if_gone(view, id, kept) else {
            tracing::error!(id, "an extension's files are gone");
            return false;
        };
        *kept = kept.clone().with_files_of(package);
        true
    });
    state
}
