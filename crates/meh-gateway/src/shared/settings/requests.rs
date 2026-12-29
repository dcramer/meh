#[cfg(test)]
mod tests;

use crate::{
    Gateway, Keep, Result,
    shared::{access::Caller, api::Routes, repositories},
};
use meh_link::{
    api::{
        Endpoint,
        settings::{Change, ChangeSettings, SetHeardAs, SetWord},
    },
    shared::setting::Setting,
};
use std::collections::BTreeSet;

pub fn routes() -> Routes {
    Routes::default()
        .on(change_settings)
        .on(set::<SetWord>)
        .on(set::<SetHeardAs>)
}

pub async fn change_settings(
    gateway: Gateway,
    caller: Caller,
    asked: ChangeSettings,
) -> Result<()> {
    asked.check()?;
    gateway.with(|core| {
        let to_look = core.act(&caller, Keep::ForSure, |step| {
            let mut to_look = BTreeSet::new();
            for change in &asked.changes {
                match change {
                    Change::AddSkills { repository, .. }
                    | Change::ConfirmSkills { repository, .. } => {
                        let was_listed =
                            repositories::all_listed(step.settings()).contains(repository);
                        let before = step.settings().sign_in_use(repository);
                        step.set(change)?;
                        let may_accept = matches!(change, Change::ConfirmSkills { .. });
                        if repositories::accept_manual_add(
                            step, repository, was_listed, before, may_accept,
                        )? {
                            to_look.insert(repository.clone());
                        }
                    }
                    _ => step.set(change)?,
                }
            }
            let listed = repositories::all_listed(step.settings());
            to_look.retain(|repository| listed.contains(repository));
            Ok(to_look)
        })?;
        for repository in &to_look {
            repositories::look_again(&mut core.view(), repository);
        }
        Ok(())
    })
}

pub async fn set<E>(gateway: Gateway, caller: Caller, asked: E) -> Result<()>
where
    E: Endpoint<Answer = ()> + Setting,
{
    gateway.with(|core| core.act(&caller, Keep::ForSure, |step| step.set(&asked)))
}
