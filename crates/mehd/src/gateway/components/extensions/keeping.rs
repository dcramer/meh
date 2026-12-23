use super::{
    State,
    offers::{self, Offer},
    store,
};
use crate::gateway::{GatewayError, Result, Step, StoreError, shared::devices};
use meh_link::{
    api::{
        extensions::{ExtensionFrom, KeepExtension, Yours},
        settings::Change,
    },
    place,
    release::Version,
    shared::setting::CantSet,
};
use meh_proto::extension::{Package, own_id};
use std::collections::BTreeSet;

fn refused(why: &str) -> GatewayError {
    GatewayError::Worker(why.into())
}

pub fn put_files(step: &mut Step, package: &Package) -> Result<()> {
    let mark = package.mark();
    store::put(step.tx(), &mark, package).map_err(StoreError::from)?;
    let files = Package {
        release: None,
        ..package.clone()
    };
    step.change(move |state: &mut State| drop(state.packages.insert(mark, files)));
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<()> {
    if step.has_unread_extensions() {
        return Ok(());
    }
    let kept = step.settings().extensions.values();
    let used: BTreeSet<_> = kept.map(|kept| kept.mark.clone()).collect();
    store::keep_only(step.tx(), |mark| used.contains(mark))?;
    step.change(move |state: &mut State| state.packages.retain(|mark, _| used.contains(mark)));
    let workers = step.index().workers.iter();
    let changed = workers.filter_map(|(worker, info)| {
        let mut now = info.clone();
        place::forget_where_its_not_chosen(step.settings(), *worker, &mut now);
        (now != *info).then_some((*worker, now))
    });
    for (worker, info) in changed.collect::<Vec<_>>() {
        devices::worker_is(step, worker, info)?;
    }
    Ok(())
}

fn keep(step: &mut Step, extension: String, package: Package) -> Result<()> {
    let keeps = KeepExtension { extension, package };
    step.set(&keeps)?;
    put_files(step, &keeps.package)
}

fn turn_on(step: &mut Step, extension: &str) -> Result<()> {
    let now_ms = step.now_ms();
    step.edit(|state| {
        state.turn_extension_on(extension, now_ms);
        Ok(())
    })
}

pub(super) fn keep_offered(step: &mut Step, offer: &Offer) -> Result<()> {
    let release = Some(Version::own().to_string());
    let package = Package {
        release,
        ..offer.package.clone()
    };
    keep(step, offer.id.clone(), package)
}

pub(super) fn add(step: &mut Step, from: ExtensionFrom) -> Result<()> {
    match from {
        ExtensionFrom::Offer { extension, mark } => add_offered(step, &extension, &mark),
        ExtensionFrom::Update { extension, mark } => {
            if !step.settings().has_on(&extension) {
                return Err(CantSet::Gone("extension").into());
            }
            add_offered(step, &extension, &mark)
        }
        ExtensionFrom::Tried { package } => keep_tried(step, package),
    }
}

fn add_offered(step: &mut Step, extension: &str, mark: &str) -> Result<()> {
    let state = step.mine::<State>();
    let mut offered = offers::now(state, step.settings(), Version::own()).into_iter();
    let offer = offered.find(|(offer, _)| offer.id == extension);
    let (offer, yours) = offer.ok_or_else(|| refused("that isn't offered any more. Look again"))?;
    if offer.mark != mark {
        return Err(refused("that changed since it was shown. Look again"));
    }
    let is_there = !state.offered.contains(&offer) || {
        let kept = step.settings().extensions.get(extension);
        kept.is_some_and(|kept| kept.mark == offer.mark)
    };
    match yours {
        Yours::Nothing if is_there => step.set(&Change::TurnExtension {
            extension: extension.to_owned(),
            on: true,
        }),
        Yours::Nothing => {
            turn_on(step, extension)?;
            keep_offered(step, &offer)
        }
        Yours::Older { .. } => keep_offered(step, &offer),
        Yours::Current => Ok(()),
        Yours::Own | Yours::Unknown => Err(refused(
            "you have one of your own with that name. Remove it first",
        )),
    }
}

pub fn keep_tried(step: &mut Step, package: Package) -> Result<()> {
    package.can_be_yours().map_err(|why| refused(&why))?;
    let name = package.name().map_err(|why| refused(&why))?;
    let extension = own_id(&name);
    turn_on(step, &extension)?;
    let release = None;
    keep(step, extension, Package { release, ..package })
}
