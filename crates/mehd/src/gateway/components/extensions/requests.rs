use super::{
    State, as_older_ones_know_it, drawings,
    keeping::{CHANGED, add, refused},
    mark_of_the_one_kept,
    offers::{self, recommended},
    shown::{Agreed, Shown},
};
use crate::gateway::{
    Gateway, Keep, Result,
    base::db::json,
    shared::{
        access::Caller,
        account,
        api::{DeviceRelay, Routes},
        settings::set,
    },
};
use meh_extensions::Extension;
use meh_link::{
    api::{
        endpoint::File,
        extensions::{
            AccountAnswer, AccountUser, AddExtension, CheckExtension, ExtensionFrom,
            GetAccountUser, GetDrawing, GetExtension, GetExtensionPackage, GetExtensions,
            GetOfferedExtensions, OfferedExtensions, PinPage, ReadAccount, TurnOption,
            WriteToAccount, Written,
            shown::{Another, Extensions, Page},
        },
        for_worker,
    },
    pairing::Bytes,
    release::Version,
    shared::setting::CantSet,
};
use meh_proto::id::DeviceId;

pub fn routes() -> Routes {
    Routes::default()
        .on(get_extensions)
        .on(get_extension)
        .on(get_offers)
        .on(add_extension)
        .on(set::<PinPage>)
        .on(set::<TurnOption>)
        .file(get_package)
        .file(get_drawing)
        .on(read_account)
        .on(write_to_account)
        .on(get_account_user)
        .relay::<CheckExtension, _>()
}

impl DeviceRelay for CheckExtension {
    type Command = for_worker::CheckExtension;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> Self::Command {
        let extension = self.extension.clone();
        for_worker::CheckExtension { extension }
    }
}

pub async fn get_extensions(gateway: Gateway, by: Caller, _: GetExtensions) -> Result<Extensions> {
    gateway.with(|core| Ok(Shown::of_all(&core.view(), &by).list()))
}

pub async fn get_extension(gateway: Gateway, by: Caller, asked: GetExtension) -> Result<Page> {
    gateway.with(|core| {
        let id = asked.extension;
        let page = Shown::of_one(&core.view(), &by, id.as_str()).page(id);
        Ok(page.ok_or(CantSet::Gone("extension"))?)
    })
}

pub async fn get_offers(
    gateway: Gateway,
    _: Caller,
    asked: GetOfferedExtensions,
) -> Result<OfferedExtensions> {
    gateway.with(|core| {
        let view = core.view();
        let (state, settings) = (view.mine::<State>(), &view.index().state);
        let offers = offers::now(state, settings, Version::own()).into_iter();
        let offers = offers.map(|(offer, yours)| offer.shown(yours, asked.knows_extensions));
        Ok(OfferedExtensions {
            offers: offers.collect(),
            recommended: recommended(&state.offered),
        })
    })
}

pub async fn read_account(
    gateway: Gateway,
    _: Caller,
    asked: ReadAccount,
) -> Result<AccountAnswer> {
    account::read(&gateway, asked).await
}

pub async fn write_to_account(
    gateway: Gateway,
    _: Caller,
    asked: WriteToAccount,
) -> Result<Written> {
    let mark = gateway.with(|core| {
        let id = asked.extension.as_str();
        mark_of_the_one_kept(&core.view(), id, asked.mark.clone())
    });
    account::write(&gateway, WriteToAccount { mark, ..asked }).await
}

pub async fn get_account_user(
    gateway: Gateway,
    _: Caller,
    asked: GetAccountUser,
) -> Result<AccountUser> {
    gateway.with(|core| account::user(&core.view(), &asked))
}

pub async fn add_extension(
    gateway: Gateway,
    caller: Caller,
    asked: AddExtension,
) -> Result<Option<Another>> {
    let extension = asked.extension();
    if let ExtensionFrom::Tried { package } = &asked.from {
        Extension::tried(package).map_err(|why| refused(&why))?;
    }
    gateway.with(|core| {
        let agreed = core.act(&caller, Keep::ForSure, |step| add(step, asked))?;
        if agreed == Agreed::Yes {
            return Ok(None);
        }
        let another = Shown::of_one(&core.view(), &caller, &extension).another(&extension);
        another.map(Some).ok_or_else(|| refused(CHANGED))
    })
}

pub async fn get_package(gateway: Gateway, _: Caller, asked: GetExtensionPackage) -> Result<File> {
    gateway.with(|core| {
        let view = core.view();
        let packages = &view.mine::<State>().packages;
        let older = || {
            let mut older = packages.values().flat_map(as_older_ones_know_it);
            older.find(|package| asked.mark == package.mark())
        };
        let package = packages.get(&asked.mark).cloned().or_else(older);
        let package = package.ok_or(CantSet::Gone("extension"))?;
        Ok(File {
            mime: "application/json".to_owned(),
            bytes: Bytes(json(&package).into_bytes()),
        })
    })
}

pub async fn get_drawing(_: Gateway, _: Caller, asked: GetDrawing) -> Result<File> {
    let png = drawings::png(&asked.sum).ok_or(CantSet::Gone("icon"))?;
    Ok(File {
        mime: "image/png".to_owned(),
        bytes: Bytes(png),
    })
}
