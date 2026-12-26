use super::{
    State,
    offers::{self, Offer},
    shown::{Agreed, agreed_to},
    store,
};
use crate::gateway::{GatewayError, Result, Step, StoreError, shared::devices};
use meh_link::{
    api::{
        extensions::{AddExtension, ExtensionFrom, KeepExtension, Yours},
        settings::Change,
    },
    place,
    release::Version,
    shared::{self, setting::CantSet},
};
use meh_proto::extension::{GitSource, Origin, Package, is_own, own_id};
use std::collections::BTreeSet;

pub(super) const CHANGED: &str = "that changed since it was shown. Look again";

pub(super) fn refused(why: &str) -> GatewayError {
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

fn keep(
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
    keep(step, offer.id.clone(), package, None)
}

fn remove_same_name_from_elsewhere(step: &mut Step, id: &str, origin: Origin) -> Result<()> {
    let now_ms = step.now_ms();
    step.edit(|state| {
        for other in state.same_name_from_elsewhere(id, origin) {
            state.remove_extension(&other, now_ms)?;
        }
        Ok(())
    })
}

pub(super) fn add(step: &mut Step, asked: AddExtension) -> Result<Agreed> {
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
    if agrees_to.is_some_and(|to| to != agreed_to(step.settings(), &extension, &mark)) {
        let settings = step.settings();
        let is_done = settings.has_on(&extension) && settings.extensions[&extension].mark == mark;
        return Ok(match is_done {
            true => Agreed::Yes,
            false => Agreed::ToAnother,
        });
    }
    let state = step.mine::<State>();
    let mut offered = offers::now(state, step.settings(), Version::own()).into_iter();
    let offer = offered.find(|(offer, _)| offer.id == extension);
    let (offer, yours) = offer.ok_or_else(|| refused("that isn't offered any more. Look again"))?;
    if offer.mark != mark {
        return match agrees_to {
            Some(_) => Ok(Agreed::ToAnother),
            None => Err(refused(CHANGED)),
        };
    }
    let is_from_meh = step.mine::<State>().offered.contains(&offer);
    let from_elsewhere = step
        .settings()
        .same_name_from_elsewhere(&offer.id, Origin::Meh);
    if is_from_meh && !from_elsewhere.is_empty() {
        if agrees_to.is_none() {
            return Err(refused(
                "you have one of your own with that name. Remove it first",
            ));
        }
        remove_same_name_from_elsewhere(step, &offer.id, Origin::Meh)?;
        keep_offered(step, &offer)?;
        turn_on(step, &offer.id)?;
        return Ok(Agreed::Yes);
    }
    add_offered(step, &offer, yours).map(|()| Agreed::Yes)
}

fn add_offered(step: &mut Step, offer: &Offer, yours: Yours) -> Result<()> {
    let extension = offer.id.as_str();
    let state = step.mine::<State>();
    let is_there = !state.offered.contains(offer) || {
        let kept = step.settings().extensions.get(extension);
        kept.is_some_and(|kept| kept.mark == offer.mark)
    };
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

pub fn keep_tried(step: &mut Step, package: Package, agrees_to: Option<&str>) -> Result<Agreed> {
    package.can_be_yours().map_err(|why| refused(&why))?;
    let name = package.name().map_err(|why| refused(&why))?;
    let extension = own_id(&name);
    let mark = package.mark();
    if agrees_to.is_some_and(|to| to != agreed_to(step.settings(), &extension, &mark)) {
        return Ok(Agreed::ToAnother);
    }
    remove_same_name_from_elsewhere(step, &extension, Origin::Own)?;
    let release = None;
    let package = Package { release, ..package };
    keep(step, extension.clone(), package, None)?;
    turn_on(step, &extension)?;
    Ok(Agreed::Yes)
}
