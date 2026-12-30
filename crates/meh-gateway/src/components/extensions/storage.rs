use super::{
    Loaded, State,
    catalog::{self, Offer},
    databases::live_revisions_from_step,
    repositories, store,
    view_model::{ApprovalOutcome, approval_digest},
};
use crate::{
    GatewayError, Result, Step, StoreError,
    shared::{devices, sign_ins},
};
use meh_link::{
    api::{
        extensions::{AddExtension, ChooseServer, ExtensionFrom, KeepExtension, Yours},
        settings::Change,
    },
    placement,
    release::Version,
    shared::{self, setting::CantSet},
};
use meh_proto::extension::{GitSource, Origin, Package, is_own, own_id};
use std::collections::BTreeSet;

pub(super) const CHANGED: &str = "that changed since it was shown. Look again";
const HAS_ANOTHER: &str = "you have another one with that name. Remove it first";

pub(super) fn refused(why: &str) -> GatewayError {
    GatewayError::Worker(why.into())
}

pub fn put_files(step: &mut Step, package: &Package) -> Result<()> {
    put_package(step, &package.mark(), package)
}

pub(super) fn put_package(step: &mut Step, mark: &str, package: &Package) -> Result<()> {
    store::put(step.tx(), mark, package).map_err(StoreError::from)?;
    let loaded = Loaded::of(package.clone());
    let mark = mark.to_owned();
    step.change(move |state: &mut State| drop(state.packages.insert(mark, loaded)));
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<()> {
    let live_dbs = live_revisions_from_step(step);
    if step.has_unread_extensions() {
        step.change(move |state: &mut State| {
            state.databases.sync_live(live_dbs, false);
        });
        return Ok(());
    }
    let kept = step.settings().extensions.values();
    let mut used: BTreeSet<_> = kept.map(|kept| kept.mark.clone()).collect();
    let catalogs = repositories::fit(step)?;
    let entries = catalogs.values().flat_map(|its| &its.entries);
    used.extend(entries.map(|its| its.mark.clone()));
    store::keep_only(step.tx(), |mark| used.contains(mark))?;
    step.change(move |state: &mut State| {
        state.packages.retain(|mark, _| used.contains(mark));
        state.databases.sync_live(live_dbs, true);
    });
    let workers = step.index().workers.iter();
    let changed = workers.filter_map(|(worker, info)| {
        let mut now = info.clone();
        placement::forget_where_its_not_chosen(step.settings(), *worker, &mut now);
        (now != *info).then_some((*worker, now))
    });
    for (worker, info) in changed.collect::<Vec<_>>() {
        devices::worker_is(step, worker, info)?;
    }
    Ok(())
}

pub(super) fn keep(
    step: &mut Step,
    extension: String,
    package: Package,
    source: Option<GitSource>,
) -> Result<()> {
    let keeps = KeepExtension {
        extension,
        package,
        source,
    };
    step.set(&keeps)?;
    put_files(step, &keeps.package)
}

pub(super) fn choose_server(step: &mut Step, asked: ChooseServer) -> Result<()> {
    let id = asked.extension.as_str();
    let mut offered = step.mine::<State>().offered.iter();
    let offer = offered.find(|offer| offer.id == id).cloned();
    let kept = step.settings().extensions.get(id);
    let kept = kept.filter(|kept| kept.origin() == Origin::Meh && step.settings().has_on(id));
    let (offer, kept) = offer.zip(kept).ok_or(CantSet::Gone("extension"))?;
    if kept.installation != asked.installation {
        return Err(refused(CHANGED));
    }
    let usual = offer
        .package
        .self_hosted_at()
        .ok_or_else(only_with_its_own)?;
    let chosen_host = asked.host.map(|typed| host_of(&typed));
    let chosen_host = chosen_host.filter(|host| *host != usual);
    if kept.chosen_host == chosen_host {
        return Ok(());
    }
    let now = kept.chosen_host.as_ref().unwrap_or(&usual);
    if asked.instead_of.is_some_and(|was| was != *now) {
        return Err(refused(CHANGED));
    }
    let installed = store::package(step.tx(), &kept.mark)?.ok_or(CantSet::Gone("extension"))?;
    let at = installed.self_hosted_at().ok_or_else(only_with_its_own)?;
    let is_the_one_offered = offer.hosted_at(&at).is_ok_and(|its| its.mark == kept.mark);
    let moved = match is_the_one_offered {
        true => &offer.package,
        false => &installed,
    };
    let moved = moved.hosted_at(chosen_host.as_ref().unwrap_or(&usual));
    let package = Package {
        release: kept.release.clone(),
        ..moved.map_err(|why| refused(&why))?
    };
    sign_ins::ends(step, asked.extension.into())?;
    let id = offer.id;
    step.edit(|state| {
        if let Some(kept) = state.extensions.get_mut(&id) {
            kept.chosen_host = chosen_host;
        }
        Ok(())
    })?;
    keep(step, id, package, None)
}

fn only_with_its_own() -> GatewayError {
    refused("it only works with its own server")
}

fn host_of(typed: &str) -> String {
    let typed = typed.trim().to_lowercase();
    let host = typed.strip_prefix("https://").unwrap_or(&typed);
    host.strip_suffix('/').unwrap_or(host).to_owned()
}

pub(super) fn turn_on(step: &mut Step, extension: &str) -> Result<()> {
    let now_ms = step.now_ms();
    step.edit(|state| {
        state.turn_extension_on(extension, now_ms);
        Ok(())
    })
}

pub(super) fn keep_offered(step: &mut Step, offer: &Offer) -> Result<()> {
    if offer.source.is_some() {
        return repositories::keep_offer(step, offer);
    }
    let release = Some(Version::own().to_string());
    let package = Package {
        release,
        ..offer.package.clone()
    };
    keep(step, offer.id.clone(), package, None)
}

pub(super) fn remove_same_name_from_elsewhere(
    step: &mut Step,
    id: &str,
    origin: Origin,
) -> Result<()> {
    let now_ms = step.now_ms();
    step.edit(|state| {
        for other in state.same_name_from_elsewhere(id, origin) {
            state.remove_extension(&other, now_ms)?;
        }
        Ok(())
    })
}

pub(super) fn add(step: &mut Step, asked: AddExtension) -> Result<ApprovalOutcome> {
    let agrees_to = asked.agrees_to.as_deref();
    let (extension, mark) = match asked.from {
        ExtensionFrom::Offer { extension, mark } => (extension, mark),
        ExtensionFrom::Update { extension, mark } => {
            if !step.settings().has_on(&extension) {
                return Err(CantSet::Gone("extension").into());
            }
            (extension, mark)
        }
        ExtensionFrom::Tried { package } => return keep_tried(step, package, agrees_to),
    };
    if agrees_to.is_some_and(|to| to != approval_digest(step.settings(), &extension, &mark)) {
        let settings = step.settings();
        let is_done = settings.has_on(&extension) && settings.extensions[&extension].mark == mark;
        return Ok(match is_done {
            true => ApprovalOutcome::Accepted,
            false => ApprovalOutcome::Stale,
        });
    }
    let state = step.mine::<State>();
    let mut offered = catalog::now(state, step.settings(), Version::own()).into_iter();
    let offer = offered.find(|(offer, _)| offer.id == extension);
    let (offer, yours) = offer.ok_or_else(|| refused("that isn't offered any more. Look again"))?;
    if offer.mark != mark {
        return match agrees_to {
            Some(_) => Ok(ApprovalOutcome::Stale),
            None => Err(refused(CHANGED)),
        };
    }
    let is_shipped = !is_own(&offer.id);
    let is_offered = |its: Offer| its == offer;
    let is_from_meh = is_shipped || catalog::offered(step.mine(), step.settings()).any(is_offered);
    let from_elsewhere = step
        .settings()
        .same_name_from_elsewhere(&offer.id, Origin::Meh);
    if is_from_meh && !from_elsewhere.is_empty() {
        if agrees_to.is_none() {
            return Err(refused(HAS_ANOTHER));
        }
        remove_same_name_from_elsewhere(step, &offer.id, Origin::Meh)?;
        if is_shipped {
            return add_offered(step, &offer, yours).map(|()| ApprovalOutcome::Accepted);
        }
        keep_offered(step, &offer)?;
        turn_on(step, &offer.id)?;
        return Ok(ApprovalOutcome::Accepted);
    }
    add_offered(step, &offer, yours).map(|()| ApprovalOutcome::Accepted)
}

fn add_offered(step: &mut Step, offer: &Offer, yours: Yours) -> Result<()> {
    let extension = offer.id.as_str();
    let kept = step.settings().extensions.get(extension);
    let is_there = kept.is_some_and(|kept| kept.mark == offer.mark);
    match yours {
        Yours::Nothing if is_there => step.set(&Change::TurnExtension {
            extension: extension.to_owned(),
            on: true,
        }),
        Yours::Nothing => {
            keep_offered(step, offer)?;
            turn_on(step, extension)
        }
        Yours::Older { .. } => keep_offered(step, offer),
        Yours::Current => Ok(()),
        Yours::Own | Yours::Unknown => Err(refused(CHANGED)),
    }
}

pub fn is_yours(settings: &shared::State, mark: &str) -> bool {
    let mut all = settings.extensions.iter();
    all.any(|(id, kept)| {
        kept.mark == mark && kept.origin() == Origin::Own && is_own(id) && settings.has_on(id)
    })
}

pub fn keep_tried(
    step: &mut Step,
    package: Package,
    agrees_to: Option<&str>,
) -> Result<ApprovalOutcome> {
    package.can_be_yours().map_err(|why| refused(&why))?;
    let name = package.name().map_err(|why| refused(&why))?;
    let extension = own_id(&name);
    let mark = package.mark();
    if agrees_to.is_some_and(|to| to != approval_digest(step.settings(), &extension, &mark)) {
        return Ok(ApprovalOutcome::Stale);
    }
    let settings = step.settings();
    let from_elsewhere = settings.same_name_from_elsewhere(&extension, Origin::Own);
    let mut unasked = from_elsewhere
        .iter()
        .filter(|id| **id != extension || settings.extensions[*id].origin() != Origin::Meh);
    if agrees_to.is_none() && unasked.next().is_some() {
        return Err(refused(HAS_ANOTHER));
    }
    remove_same_name_from_elsewhere(step, &extension, Origin::Own)?;
    let release = None;
    let package = Package { release, ..package };
    keep(step, extension.clone(), package, None)?;
    turn_on(step, &extension)?;
    Ok(ApprovalOutcome::Accepted)
}
