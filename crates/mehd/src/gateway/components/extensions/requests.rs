use super::{State, keeping::add, offers::yours};
use crate::gateway::{
    Gateway, Keep, Result,
    base::db::json,
    shared::{access::Caller, api::Routes},
};
use meh_link::{
    api::{
        endpoint::File,
        extensions::{AddExtension, GetExtensionPackage, GetOfferedExtensions, OfferedExtensions},
    },
    pairing::Bytes,
    release::Version,
    shared::setting::CantSet,
};

pub fn routes() -> Routes {
    Routes::default()
        .on(get_offers)
        .on(add_extension)
        .file(get_package)
}

pub async fn get_offers(
    gateway: Gateway,
    _: Caller,
    _: GetOfferedExtensions,
) -> Result<OfferedExtensions> {
    gateway.with(|core| {
        let view = core.view();
        let (state, settings) = (view.mine::<State>(), &view.index().state);
        let offers = state.offered.iter();
        let offers = offers.map(|offer| offer.shown(yours(state, settings, offer, Version::own())));
        Ok(OfferedExtensions {
            offers: offers.collect(),
        })
    })
}

pub async fn add_extension(gateway: Gateway, caller: Caller, asked: AddExtension) -> Result<()> {
    gateway.with(|core| core.act(&caller, Keep::ForSure, |step| add(step, asked.from)))
}

pub async fn get_package(gateway: Gateway, _: Caller, asked: GetExtensionPackage) -> Result<File> {
    gateway.with(|core| {
        let view = core.view();
        let package = view.mine::<State>().packages.get(&asked.mark);
        let package = package.ok_or(CantSet::Gone("extension"))?;
        Ok(File {
            mime: "application/json".to_owned(),
            bytes: Bytes(json(package).into_bytes()),
        })
    })
}
