use super::{
    adding::add_connector,
    icons::{get_icon, look_for_icons},
    keys::{remove_connector_key, set_connector_key},
    offers::get_offers,
    serving,
    skills::{get_connector_skill, get_connector_skill_file, is_there, turn_connector_skill},
    state::Known,
    tools_of,
    trying::{again, asks_if_its_open, try_connector},
};
use crate::gateway::{
    Gateway, Result, View,
    shared::{access::Caller, api::Routes, settings::set, sign_ins},
};
use meh_link::{
    api::{
        connectors::{
            ChangeConnector, ConnectorPage, FinishSignIn, GetConnector, RemoveConnector, SignOut,
            SignedOut,
        },
        tools::{ConnectorTools, GetConnectorTools},
    },
    shared::Whose,
};

pub fn routes() -> Routes {
    Routes::default()
        .on(get_connector)
        .on(get_connector_tools)
        .on(get_connector_skill)
        .on(get_connector_skill_file)
        .on(turn_connector_skill)
        .on(add_connector)
        .on(get_offers)
        .on(set_connector_key)
        .on(remove_connector_key)
        .on(sign_ins::start)
        .on(finish)
        .on(sign_out)
        .on(try_connector)
        .on(look_for_icons)
        .file(get_icon)
        .on(set::<ChangeConnector>)
        .on(set::<RemoveConnector>)
}

async fn finish(gateway: Gateway, caller: Caller, asked: FinishSignIn) -> Result<()> {
    sign_ins::finish(gateway, caller, asked, again).await
}

pub(super) async fn sign_out(
    gateway: Gateway,
    caller: Caller,
    asked: SignOut,
) -> Result<SignedOut> {
    sign_ins::sign_out(gateway, caller, asked, asks_if_its_open).await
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

pub(super) fn tools_there(view: &View, whose: Whose) -> Result<ConnectorTools> {
    match whose {
        Whose::Connector(id) => tools_of(view, id),
        Whose::Extension(_) => serving::described(view, whose),
    }
}
