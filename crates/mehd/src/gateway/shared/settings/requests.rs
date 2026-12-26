#[cfg(test)]
mod tests;

use crate::gateway::{
    Gateway, Keep, Result,
    shared::{access::Caller, api::Routes},
};
use meh_link::{
    api::{
        Endpoint,
        settings::{ChangeSettings, SetHeardAs, SetWord},
    },
    shared::setting::Setting,
};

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
        core.act(&caller, Keep::ForSure, |step| {
            let mut changes = asked.changes.iter();
            changes.try_for_each(|change| step.set(change))
        })
    })
}

pub async fn set<E>(gateway: Gateway, caller: Caller, asked: E) -> Result<()>
where
    E: Endpoint<Answer = ()> + Setting,
{
    gateway.with(|core| core.act(&caller, Keep::ForSure, |step| step.set(&asked)))
}
