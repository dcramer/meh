#[cfg(test)]
mod tests;

use super::{
    State,
    serving::{self, BYTES_AT_ONCE, EndsIfLeft, Known, now_known},
    skills, tools_described,
};
use crate::{
    connectors::{Learned, Serving, Spoke, described::Described, tried::Tried},
    gateway::{
        Gateway, Keep, Result, Step, View, While, base::secrets::SecretId, shared::sign_ins,
    },
    mcp::{
        Address, Client, Hidden, Place, Refusal, Room,
        skills::{GET, LookUps, are_served},
    },
    now_ms,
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

const LONGEST: Duration = Duration::from_secs(30);

struct Asked {
    was: McpServer,
    serving: Serving,
    secrets: BTreeMap<String, String>,
    addresses: BTreeSet<String>,
}

struct Found {
    learned: Learned,
    hidden: Hidden,
    spoke: Spoke,
    gone: BTreeSet<String>,
}

pub(super) fn lacks_a_sign_in(view: &View, whose: Whose) -> bool {
    let settings = &view.index().state;
    serving::of(settings, whose).is_some()
        && settings.signs_in(whose)
        && sign_ins::of(view, whose).is_none()
}

pub(super) fn those_without_a_sign_in(view: &View) -> Vec<Whose> {
    let all = serving::everyone(&view.index().state);
    all.filter(|whose| lacks_a_sign_in(view, *whose)).collect()
}

pub(super) async fn goes_on_if_anybody_may(gateway: &Gateway, id: ConnectorId) -> Result<()> {
    let Some(asked) = gateway.with(|core| what_to_ask(&core.view(), id)) else {
        return Ok(());
    };
    match timeout(LONGEST, finds(&asked)).await {
        Ok(Ok(found)) => goes_on(gateway, id, asked, found),
        Ok(Err(why)) => {
            tracing::debug!("{id} isn't open to anybody: {}", why.message);
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

fn what_to_ask(view: &View, id: ConnectorId) -> Option<Asked> {
    if !lacks_a_sign_in(view, id.into()) {
        return None;
    }
    let settings = &view.index().state;
    let mut serving = serving::of(settings, id.into())?;
    let was = serving.server.clone();
    if let McpServer::Http { sign_in, .. } = &mut serving.server {
        *sign_in = false;
    }
    let held = |name: &str| sign_ins::to_lend(view.index(), view.secrets(), name);
    let (secrets, _) = serving.secrets(held).ok()?;
    Some(Asked {
        was,
        serving,
        secrets,
        addresses: skills::addresses(view, id.into()),
    })
}

async fn finds(asked: &Asked) -> std::result::Result<Found, Refusal> {
    let McpServer::Http { url, .. } = &asked.serving.server else {
        return Err("it isn't a server on the web".into());
    };
    let hidden = Hidden::new(asked.secrets.values(), None);
    let place = Place::Web(Address {
        url: url.clone(),
        secrets: asked.secrets.clone(),
        token: None,
        hears: None,
        settings: asked.serving.settings(),
        room: Some(Room::of(BYTES_AT_ONCE)),
        through: None,
    });
    let client = Arc::new(Client::connect(&place, hidden.clone(), None).await?);
    let _ends = EndsIfLeft::without_an_account(client.clone());
    let (learned, gone) = looks(&client, asked).await?;
    Ok(Found {
        learned,
        hidden,
        spoke: Spoke::now(client.era()),
        gone,
    })
}

async fn looks(
    client: &Client,
    asked: &Asked,
) -> std::result::Result<(Learned, BTreeSet<String>), Refusal> {
    let mut gone = BTreeSet::new();
    let mut listed = client.list_tools().await?;
    if are_served(client.hello()) {
        let Some(found) = listed.skills.take() else {
            return Err("it didn't list its skills".into());
        };
        let mut its = LookUps::of(&asked.addresses, Some(found), Default::default());
        while let Some(uri) = its.asks() {
            let answer = client.request(GET, json!({"uri": uri}));
            its.hears(&uri, answer).await;
        }
        let found = its.found();
        gone.clone_from(&found.gone);
        listed.skills = Some(found);
    } else {
        gone.clone_from(&asked.addresses);
    }
    let learned = Learned::new(&asked.serving, client.hello(), listed, None);
    Ok((learned, gone))
}

fn goes_on(gateway: &Gateway, id: ConnectorId, asked: Asked, found: Found) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let its = step.settings().connectors.get(&id);
            let is_the_same = its.is_some_and(|its| its.server == asked.was);
            let whose = id.into();
            let is_signed_in = step.secrets().get(&SecretId::SignIn { whose }).is_some();
            match is_the_same && !is_signed_in {
                true => is_open(step, id, asked.serving, found),
                false => Ok(()),
            }
        })
    })
}

fn is_open(step: &mut Step, id: ConnectorId, serving: Serving, found: Found) -> Result<()> {
    let Found {
        learned,
        hidden,
        spoke,
        gone,
    } = found;
    step.edit(|state| {
        state.goes_on_without_a_sign_in(id);
        Ok(())
    })?;
    let described = Described::of(&learned, &hidden).is;
    tools_described(step, id, serving.server.mark(), None, &described, &gone)?;
    let known = Known {
        learned: Some(Arc::new(learned)),
        tried: Tried::listed(now_ms()),
        spoke: Some(spoke),
    };
    now_known(step, &serving, known)?;
    step.change(move |state: &mut State| drop(state.couldnt_try.remove(&id.into())));
    Ok(())
}
