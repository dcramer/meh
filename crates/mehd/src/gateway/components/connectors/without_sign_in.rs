#[cfg(test)]
mod tests;

use super::{
    State,
    connecting::connect,
    serving::{self, BYTES_AT_ONCE, EndsIfLeft, Known, now_known},
    skills, tools_described,
};
use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While, base::secrets::SecretId, shared::sign_ins,
    },
    now_ms,
};
use meh_daemon_common::{
    mcp::{
        Address, Client, Hidden, Refusal, Room,
        skills::{Found, GET, LookUps, are_served},
    },
    mcp_servers::{CachedEra, ConnectionStatus, ServerCapabilities, ServerConfig, ToolSummaries},
};
use meh_link::shared::{McpServer, Whose};
use meh_proto::id::ConnectorId;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

struct ProbeRequest {
    original_server: McpServer,
    config: ServerConfig,
    secrets: BTreeMap<String, String>,
    skill_uris: BTreeSet<String>,
}

struct ProbeResult {
    capabilities: ServerCapabilities,
    hidden: Hidden,
    era: CachedEra,
}

pub(super) fn lacks_sign_in(view: &View, whose: Whose) -> bool {
    let settings = &view.index().state;
    serving::of(settings, whose).is_some()
        && settings.signs_in(whose)
        && sign_ins::of(view, whose).is_none()
}

pub(super) fn all_lacking_sign_in(view: &View) -> Vec<Whose> {
    let all = serving::everyone(&view.index().state);
    all.filter(|whose| lacks_sign_in(view, *whose)).collect()
}

pub(super) async fn try_without_sign_in(gateway: &Gateway, id: ConnectorId) -> Result<()> {
    let Some(request) = gateway.with(|core| build_probe(&core.view(), id)) else {
        return Ok(());
    };
    match timeout(PROBE_TIMEOUT, run_probe(gateway, id, &request)).await {
        Ok(Ok(result)) => save_if_still_signed_out(gateway, id, request, result),
        Ok(Err(why)) => {
            tracing::debug!("{id} isn't open to anybody: {}", why.message);
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

fn build_probe(view: &View, id: ConnectorId) -> Option<ProbeRequest> {
    if !lacks_sign_in(view, id.into()) {
        return None;
    }
    let settings = &view.index().state;
    let mut config = serving::of(settings, id.into())?;
    let original_server = config.server.clone();
    if let McpServer::Http { sign_in, .. } = &mut config.server {
        *sign_in = false;
    }
    let (secrets, _) = serving::secrets_of(view, &config).ok()?;
    Some(ProbeRequest {
        original_server,
        config,
        secrets,
        skill_uris: skills::addresses(view, id.into()),
    })
}

async fn run_probe(
    gateway: &Gateway,
    id: ConnectorId,
    request: &ProbeRequest,
) -> std::result::Result<ProbeResult, Refusal> {
    let McpServer::Http { url, .. } = &request.config.server else {
        return Err("it isn't a server on the web".into());
    };
    let hidden = Hidden::new(request.secrets.values(), None);
    let address = Address {
        url: url.clone(),
        secrets: request.secrets.clone(),
        token: None,
        hears: None,
        settings: request.config.settings(),
        room: Some(Room::of(BYTES_AT_ONCE)),
        through: None,
    };
    let connected = connect(gateway, id.into(), address, hidden.clone(), None).await;
    let client = Arc::new(connected?);
    let _ends = EndsIfLeft::without_an_account(client.clone());
    let capabilities = fetch_capabilities(&client, request).await?;
    Ok(ProbeResult {
        capabilities,
        hidden,
        era: CachedEra::now(client.era()),
    })
}

async fn fetch_capabilities(
    client: &Client,
    request: &ProbeRequest,
) -> std::result::Result<ServerCapabilities, Refusal> {
    let mut listed = client.list_tools().await?;
    if are_served(client.hello()) {
        let Some(found) = listed.skills.take() else {
            return Err("it didn't list its skills".into());
        };
        let mut lookups = LookUps::of(&request.skill_uris, Some(found), Default::default());
        while let Some(uri) = lookups.asks() {
            let answer = client.request(GET, json!({"uri": uri}));
            lookups.hears(&uri, answer).await;
        }
        listed.skills = Some(lookups.found());
    } else {
        listed.skills = Some(Found::none_of(request.skill_uris.clone()));
    }
    Ok(ServerCapabilities::new(
        &request.config,
        client.hello(),
        listed,
        None,
    ))
}

fn save_if_still_signed_out(
    gateway: &Gateway,
    id: ConnectorId,
    request: ProbeRequest,
    result: ProbeResult,
) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let connector = step.settings().connectors.get(&id);
            let is_unchanged = connector.is_some_and(|item| item.server == request.original_server);
            let whose = id.into();
            let is_signed_in = step.secrets().get(&SecretId::SignIn { whose }).is_some();
            match is_unchanged && !is_signed_in {
                true => apply_probe_result(step, id, request.config, result),
                false => Ok(()),
            }
        })
    })
}

fn apply_probe_result(
    step: &mut Step,
    id: ConnectorId,
    config: ServerConfig,
    result: ProbeResult,
) -> Result<()> {
    let ProbeResult {
        capabilities,
        hidden,
        era,
    } = result;
    step.edit(|state| {
        state.goes_on_without_a_sign_in(id);
        Ok(())
    })?;
    let described = ToolSummaries::of(&capabilities, &hidden).tools;
    tools_described(step, id, config.server.mark(), None, &described)?;
    let known = Known {
        learned: Some(Arc::new(capabilities)),
        tried: ConnectionStatus::connected(now_ms()),
        spoke: Some(era),
    };
    now_known(step, &config, known)?;
    step.change(move |state: &mut State| drop(state.couldnt_try.remove(&id.into())));
    Ok(())
}
