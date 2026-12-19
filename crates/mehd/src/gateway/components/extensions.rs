mod keeping;
mod offers;
mod requests;
mod store;
#[cfg(test)]
mod tests;
mod updating;

pub use keeping::{fit, package, put_files};
pub use requests::routes;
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
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        packages: store::packages(tx)?,
        offered: offers::all(),
    })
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
