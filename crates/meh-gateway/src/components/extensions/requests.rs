use super::{
    State, as_older_ones_know_it,
    catalog::{self, recommended},
    full_package, icons,
    installing::{InstallExtension, ToInstall, to_install},
    mark_of_the_one_kept, package_without_provider_oauth, repositories,
    storage::{CHANGED, add, choose_server, refused},
    store,
    view_model::{ApprovalOutcome, ExtensionViewModel},
};
use crate::{
    Gateway, Keep, Result, View,
    base::db::json,
    shared::{
        access::{Caller, WorkerCaller},
        account,
        api::{DeviceRelay, Routes},
        permissions::{self, Approval, GuardedAction as _, Look},
        repositories as shared_repositories,
        settings::set,
    },
};
use meh_extensions::Extension;
use meh_link::{
    api::{
        endpoint::File,
        extensions::{
            AccountAnswer, AccountUser, AddExtension, AddFromRepository, AddRepository,
            CheckExtension, ChooseServer, ExtensionFrom, GetAccountUser, GetDrawing, GetExtension,
            GetExtensionPackage, GetExtensions, GetOfferedExtensions, OfferedExtensions, PinPage,
            ReadAccount, RemoveRepository, TurnOption, WriteToAccount, Written,
            view_model::{Another, ExtensionPageView, ExtensionsView},
        },
        worker_commands,
    },
    pairing::Bytes,
    release::Version,
    shared::setting::CantSet,
};
use meh_proto::{extension::Origin, id::DeviceId};
use std::ops::ControlFlow::{self, Break, Continue};

pub fn routes() -> Routes {
    Routes::default()
        .on(get_extensions)
        .on(get_extension)
        .on(get_offers)
        .on(add_extension)
        .on(add_repository)
        .on(remove_repository)
        .on(add_from_repository)
        .on(set::<PinPage>)
        .on(set::<TurnOption>)
        .on(choose_server_of)
        .file(get_package)
        .file(get_drawing)
        .on(read_account)
        .on(write_to_account)
        .on(get_account_user)
        .relay::<CheckExtension, _>()
}

impl DeviceRelay for CheckExtension {
    type Command = worker_commands::CheckExtension;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> Self::Command {
        let extension = self.extension.clone();
        worker_commands::CheckExtension { extension }
    }
}

pub async fn get_extensions(
    gateway: Gateway,
    by: Caller,
    _: GetExtensions,
) -> Result<ExtensionsView> {
    gateway.with(|core| Ok(ExtensionViewModel::for_all(&core.view(), &by).list()))
}

pub async fn get_extension(
    gateway: Gateway,
    by: Caller,
    asked: GetExtension,
) -> Result<ExtensionPageView> {
    gateway.with(|core| {
        let id = asked.extension;
        let page = ExtensionViewModel::for_one(&core.view(), &by, id.as_str()).page(id);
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
        let offers = catalog::now(state, settings, Version::own()).into_iter();
        let offers = offers.map(|(offer, yours)| {
            let full = offer
                .package
                .to_fetch
                .is_some()
                .then(|| full_package(&view, &offer.mark))
                .flatten();
            offer.shown_with(full.as_ref(), yours, asked.knows_extensions)
        });
        Ok(OfferedExtensions {
            offers: offers.collect(),
            recommended: recommended(),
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
        let outcome = core.act(&caller, Keep::ForSure, |step| add(step, asked))?;
        if outcome == ApprovalOutcome::Accepted {
            return Ok(None);
        }
        let another = ExtensionViewModel::for_one(&core.view(), &caller, &extension)
            .refreshed_prompt(&extension, Origin::Meh);
        another.map(Some).ok_or_else(|| refused(CHANGED))
    })
}

pub async fn choose_server_of(gateway: Gateway, caller: Caller, asked: ChooseServer) -> Result<()> {
    gateway.with(|core| core.act(&caller, Keep::ForSure, |step| choose_server(step, asked)))
}

pub async fn add_repository(gateway: Gateway, caller: Caller, asked: AddRepository) -> Result<()> {
    gateway.with(|core| {
        let is_accepted = core.act(&caller, Keep::ForSure, |step| {
            repositories::add_listed(step, &asked)
        })?;
        if is_accepted {
            shared_repositories::look_again(&mut core.view(), &asked.repository);
        }
        Ok(())
    })
}

pub async fn remove_repository(
    gateway: Gateway,
    caller: Caller,
    asked: RemoveRepository,
) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            repositories::remove(step, &asked)
        })
    })
}

pub async fn add_from_repository(
    gateway: Gateway,
    caller: Caller,
    asked: AddFromRepository,
) -> Result<Option<Another>> {
    match approve_install(&gateway, &caller, &asked)? {
        Continue(approval) => install_approved(&gateway, &caller, &asked, approval).await,
        Break(answer) => Ok(answer),
    }
}

fn another_from_repository(
    view: &View,
    caller: &Caller,
    asked: &AddFromRepository,
) -> Result<Option<Another>> {
    let model = ExtensionViewModel::for_one(view, caller, &asked.extension);
    let another = model.refreshed_prompt(&asked.extension, Origin::Repository(asked.repository));
    another.map(Some).ok_or_else(|| refused(CHANGED))
}

pub(super) fn approve_install(
    gateway: &Gateway,
    caller: &Caller,
    asked: &AddFromRepository,
) -> Result<ControlFlow<Option<Another>, Approval<InstallExtension>>> {
    gateway.with(|core| {
        let view = core.view();
        Ok(match to_install(view.mine(), &view.index().state, asked)? {
            ToInstall::Now(action) => {
                Continue(permissions::approve_by_hand(&view, caller, action)?)
            }
            ToInstall::IsThere => Break(None),
            ToInstall::Another => Break(another_from_repository(&view, caller, asked)?),
        })
    })
}

pub(super) async fn install_approved(
    gateway: &Gateway,
    caller: &Caller,
    asked: &AddFromRepository,
    approval: Approval<InstallExtension>,
) -> Result<Option<Another>> {
    let checked = InstallExtension::prepare(&Look::new(gateway.clone()), &approval).await;
    gateway.with(|core| {
        let view = core.view();
        match to_install(view.mine(), &view.index().state, asked)? {
            ToInstall::Now(_) => core.apply_approved(approval, checked?).map(|_| None),
            ToInstall::IsThere => Ok(None),
            ToInstall::Another => another_from_repository(&view, caller, asked),
        }
    })
}

pub async fn get_package(gateway: Gateway, _: Caller, asked: GetExtensionPackage) -> Result<File> {
    gateway.with(|core| {
        let view = core.view();
        let whole = view.read(|db| store::package(db, &asked.mark))?;
        let package = whole.or_else(|| {
            let candidates: Vec<String> = view
                .mine::<State>()
                .packages
                .iter()
                .filter(|(_, loaded)| {
                    !loaded
                        .kept
                        .is_known_to(meh_link::api::devices::BEFORE_CLIENTS_SAID)
                        && !(!loaded.package.code.is_empty()
                            && loaded.package.is_in_the_old_shape())
                })
                .map(|(mark, _)| mark.clone())
                .collect();
            candidates.iter().find_map(|mark| {
                let package = full_package(&view, mark)?;
                as_older_ones_know_it(&package).find(|older| asked.mark == older.mark())
            })
        });
        let package = package.ok_or(CantSet::Gone("extension"))?;
        Ok(File {
            mime: "application/json".to_owned(),
            bytes: Bytes(json(&package).into_bytes()),
        })
    })
}

pub async fn files_for_device(gateway: Gateway, _: WorkerCaller, mark: String) -> Result<Vec<u8>> {
    gateway.with(|core| {
        let view = core.view();
        let kept_marks: Vec<(String, bool)> = view
            .index()
            .state
            .extensions
            .values()
            .map(|kept| {
                let may_downgrade = !kept.is_known_to(meh_link::api::devices::BEFORE_CLIENTS_SAID);
                (kept.mark.clone(), may_downgrade)
            })
            .collect();
        let exact = kept_marks
            .iter()
            .any(|(kept, _)| *kept == mark)
            .then(|| view.read(|db| store::package(db, &mark)))
            .transpose()?
            .flatten();
        let package = match exact {
            Some(package) => Some(package),
            None => kept_marks
                .iter()
                .filter(|(_, may_downgrade)| *may_downgrade)
                .find_map(|(kept, _)| {
                    let full = full_package(&view, kept)?;
                    as_older_ones_know_it(&full).find(|older| older.mark() == mark)
                }),
        };
        let package = package.or_else(|| {
            let all = view.index().state.extensions.values();
            let mut stripped = all.filter_map(|kept| package_without_provider_oauth(&view, kept));
            stripped.find(|package| package.mark() == mark)
        });
        let package = package.ok_or(CantSet::Gone("extension"))?;
        Ok(json(&package).into_bytes())
    })
}

pub async fn get_drawing(_: Gateway, _: Caller, asked: GetDrawing) -> Result<File> {
    let png = icons::png(&asked.sum).ok_or(CantSet::Gone("icon"))?;
    Ok(File {
        mime: "image/png".to_owned(),
        bytes: Bytes(png),
    })
}
