use super::{
    adding::{next_of, to_add},
    icons::look_for_icons,
    keys::{remove_connector_key, set_connector_key},
    offers::get_offers,
    serving,
    skills::is_there,
    state::Known,
    tools_of,
    trying::{again, schedule_sign_in_probe, try_connector},
    was_removed,
};
use crate::{
    Gateway, Result, View,
    shared::{access::Caller, api::Routes, permissions::approve_by_hand, settings::set, sign_ins},
};
use meh_link::{
    api::{
        connectors::{
            AddConnector, Added, ChangeConnector, ConnectorPage, FinishSignIn, GetConnector, Next,
            RemoveConnector, SignOut, SignedOut,
        },
        tools::{ConnectorTools, GetConnectorTools},
    },
    shared::ToolOwner,
};

pub fn routes() -> Routes {
    Routes::default()
        .on(get_connector)
        .on(get_connector_tools)
        .on(add_connector)
        .on(get_offers)
        .on(set_connector_key)
        .on(remove_connector_key)
        .on(sign_ins::start)
        .on(finish)
        .on(sign_out)
        .on(try_connector)
        .on(look_for_icons)
        .on(set::<ChangeConnector>)
        .on(set::<RemoveConnector>)
}

pub(super) async fn add_connector(
    gateway: Gateway,
    caller: Caller,
    asked: AddConnector,
) -> Result<Added> {
    let id = asked.connector;
    if let Some(next) = gateway.with(|core| next_of(&core.view(), id)) {
        return Ok(Added { next });
    }
    let (action, prepared) = to_add(&gateway, &caller, asked).await?;
    gateway.with(|core| {
        let approval = approve_by_hand(&core.view(), &caller, action)?;
        core.apply_approved(approval, prepared)?;
        let next = next_of(&core.view(), id).ok_or_else(was_removed)?;
        if next != Next::SignIn {
            again(&mut core.view(), &caller, id.into());
        }
        Ok(Added { next })
    })
}

async fn finish(gateway: Gateway, caller: Caller, asked: FinishSignIn) -> Result<()> {
    sign_ins::finish(gateway, caller, asked, again).await
}

pub(super) async fn sign_out(
    gateway: Gateway,
    caller: Caller,
    asked: SignOut,
) -> Result<SignedOut> {
    sign_ins::sign_out(gateway, caller, asked, schedule_sign_in_probe).await
}

pub async fn get_connector(
    gateway: Gateway,
    _: Caller,
    asked: GetConnector,
) -> Result<ConnectorPage> {
    let id = asked.connector;
    gateway.with(|core| {
        let view = core.view();
        is_there(&view.index().state, id)?;
        Ok(Known::of(&view).page(id))
    })
}

pub async fn get_connector_tools(
    gateway: Gateway,
    _: Caller,
    GetConnectorTools { connector }: GetConnectorTools,
) -> Result<ConnectorTools> {
    gateway.with(|core| tools_there(&core.view(), connector))
}

pub(super) fn tools_there(view: &View, whose: ToolOwner) -> Result<ConnectorTools> {
    match whose {
        ToolOwner::Connector(id) => tools_of(view, id),
        ToolOwner::Extension(_) => serving::described(view, whose),
    }
}
