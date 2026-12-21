macro_rules! packages {
    ($($folder:literal [$($file:literal),*]),* $(,)?) => {
        [$({
            let mut package = Package::new(from!($folder, "plugin.json"), "");
            $(package.files.insert($file.to_owned(), from!($folder, $file).into());)*
            package.code = package.files.remove(CODE).unwrap_or_default();
            package
        }),*]
    };
}

macro_rules! from {
    ($folder:literal, $file:literal) => {
        include_str!(concat!(
            "../../../../../meh-extensions/extensions/",
            $folder,
            "/",
            $file
        ))
    };
}

mod keeping;
mod offers;
mod requests;
mod shipped;
mod store;
#[cfg(test)]
mod tests;
mod updating;

pub use keeping::fit;
pub use requests::routes;
pub use shipped::sentrys_app;
pub use store::packages_of_their_own;
pub use updating::follow;

use crate::gateway::{Result, View, base::Tx};
use meh_link::shared;
use meh_proto::extension::Package;
use offers::Offer;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    packages: BTreeMap<String, Package>,
    offered: Vec<Offer>,
    shipped: Vec<Offer>,
}

pub fn load(tx: &Tx, sentrys_app: &str) -> Result<State> {
    Ok(State {
        packages: store::packages(tx)?,
        offered: offers::all(),
        shipped: shipped::all(sentrys_app),
    })
}

pub fn without_newer(state: &mut shared::State, knows: u32) {
    let kept = state.extensions.iter_mut();
    for (id, kept) in kept.filter(|(_, kept)| !kept.is_known_to(knows)) {
        match kept.as_known_to(knows) {
            Some(older) => *kept = older,
            None => drop(state.extensions_off.insert(id.clone())),
        }
    }
}

pub fn with_files(view: &View, mut state: shared::State) -> shared::State {
    let packages = &view.mine::<State>().packages;
    let now = &view.index().state.extensions;
    state.extensions.retain(|id, kept| {
        if !packages.contains_key(&kept.mark)
            && let Some(newer) = now.get(id)
        {
            *kept = newer.clone();
        }
        let Some(package) = packages.get(&kept.mark) else {
            tracing::error!(id, "an extension's files are gone");
            return false;
        };
        *kept = kept.clone().with_files_of(package);
        true
    });
    state
}
