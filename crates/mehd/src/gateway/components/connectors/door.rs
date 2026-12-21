mod changes;
#[cfg(test)]
mod tests;

use super::serving::{called, runs_there, until_its_listed};
use crate::{
    connectors::calling::Calling,
    gateway::{Gateway, View, shared::sign_ins},
    internet::is_usual,
    mcp::{Hidden, Refusal, Token},
    store::connector_calls,
    streamed::Moved,
    swapping::{Asks, RealOne, is_plain, passed_on_if_any},
    way::{ThroughDoor, said},
};
use axum::{
    http::{HeaderValue, StatusCode, header::AUTHORIZATION},
    response::Response,
};
use meh_link::{
    api::{
        calls::{Call, Did},
        door::{AskThroughDoor, FROM_THE_SERVICE, opened_for},
    },
    place,
    shared::Whose,
};
use meh_proto::{extension::ours_in, id::DeviceId};
use serde_json::json;
use std::time::Duration;
use tokio::sync::watch;
use url::Url;

const CHANGED: &str = "that changed in meh while this ran. Run it again";
const QUIET_FOR: Duration = Duration::from_secs(30 * 60);
type Allowed<T> = Result<T, String>;

struct Signed {
    http: reqwest::Client,
    token: Token,
}

fn may(view: &View, worker: DeviceId, asked: &AskThroughDoor) -> Allowed<String> {
    let AskThroughDoor {
        thread,
        extension: id,
        command,
        opened_for: its,
        url,
        ..
    } = asked;
    runs_there(view, worker, *thread)?;
    let settings = &view.index().state;
    let now = opened_for(settings, worker, *id, command)?;
    if !place::is_chosen(view.index(), id.as_str(), worker) {
        return Err(format!("{command} isn't for this device in meh"));
    }
    let kept = settings.extensions.get(id.as_str()).ok_or(CHANGED)?;
    let ours = ours_in(&kept.manifest)?;
    if now != *its || !asked.is_for_one_of(&ours.commands) {
        return Err(CHANGED.to_owned());
    }
    let at = Url::parse(url).map_err(|_| "that isn't an address".to_owned())?;
    let host = at.host_str().unwrap_or_default();
    let is_the_servers = |host: &str| kept.service.as_ref().is_some_and(|its| its.host() == host);
    let account = ours.account.as_ref();
    let word = account.and_then(|its| its.word_for(host));
    let word = word.filter(|_| is_usual(&at) && !is_the_servers(host));
    let word = word.map(str::to_owned);
    word.ok_or_else(|| format!("{host} isn't behind {command}'s sign-in"))
}

fn signs(view: &View, worker: DeviceId, asked: &AskThroughDoor, at: &Url) -> Allowed<Signed> {
    let word = may(view, worker, asked)?;
    let whose = Whose::Extension(asked.extension);
    let host = at.host_str().unwrap_or_default();
    let can_come_back = sign_ins::can_come_back(view, whose);
    let value = sign_ins::token(&view.index().state, view.secrets(), whose);
    let value = value.filter(|_| can_come_back);
    let value = value.ok_or_else(|| match can_come_back {
        true => format!("meh couldn't renew your sign-in to {host}. Run it again"),
        false => format!("{host} wants you to sign in to it again in meh"),
    })?;
    let http = sign_ins::guarded(view).ok_or("meh can't reach the internet from here")?;
    let token = Token { word, value };
    Ok(Signed { http, token })
}

async fn closes(
    gateway: Gateway,
    worker: DeviceId,
    asked: AskThroughDoor,
    mut until_out: Option<watch::Receiver<()>>,
    moved: Moved,
) -> String {
    let mut who_may = gateway.with(|core| core.view().hears_who_may());
    let may_not = async {
        loop {
            let may = gateway.with(|core| may(&core.view(), worker, &asked));
            if let Err(why) = may {
                return why;
            }
            if who_may.changed().await.is_err() {
                return CHANGED.to_owned();
            }
        }
    };
    let is_out = async {
        match &mut until_out {
            Some(until_out) => drop(until_out.changed().await),
            None => std::future::pending().await,
        }
        gateway.why_its_out(worker).to_string()
    };
    tokio::select! {
        why = may_not => why,
        why = is_out => why,
        () = moved.stops_for(QUIET_FOR) => "nothing came through for too long".to_owned(),
    }
}

fn no(why: &str) -> Response {
    said(StatusCode::FORBIDDEN, why)
}

pub async fn carry(
    gateway: Gateway,
    worker: DeviceId,
    until_out: Option<watch::Receiver<()>>,
    errand: ThroughDoor,
) -> Response {
    let ThroughDoor {
        asked,
        method,
        headers,
        body,
    } = errand;
    until_its_listed(&gateway, asked.thread).await;
    let whose = Whose::Extension(asked.extension);
    if let Err(why) = gateway.with(|core| may(&core.view(), worker, &asked)) {
        return no(&why);
    }
    sign_ins::renew_if_over(&gateway, whose).await;
    let at = Url::parse(&asked.url).expect("it was just read");
    let signed = gateway.with(|core| signs(&core.view(), worker, &asked, &at));
    let Signed { http, token } = match signed {
        Ok(signed) => signed,
        Err(why) => return no(&why),
    };
    let real = RealOne::new(AUTHORIZATION, &token.header(), token.as_its_sent());
    let Some(real) = real else {
        return no("meh can't send that sign-in");
    };
    let hidden = Hidden::new([], Some(&token));
    let keeps = |did: &Did| {
        let call = Call {
            thread: asked.thread,
            did: did.clone(),
        };
        called(&gateway, whose, |db| {
            connector_calls::put_change(db, whose, &call)
        });
    };
    let moved = Moved::now();
    let ends = closes(
        gateway.clone(),
        worker,
        asked.clone(),
        until_out,
        moved.clone(),
    );
    let mut ends = Box::pin(ends);
    let what_changes = tokio::select! {
        biased;
        why = &mut ends => return no(&why),
        what_changes = changes::what_changes(&method, &at, body) => what_changes,
    };
    let Ok((what_changes, body)) = what_changes else {
        return said(StatusCode::BAD_REQUEST, "that broke off on its way");
    };
    let calling = what_changes.map(|what| {
        let named = json!({"name": what});
        Calling::begins(&named, hidden, keeps)
    });
    let asks = Asks {
        method,
        at: &at,
        headers: &headers,
        body: passed_on_if_any(body, &moved),
        to_switch_to: None,
    };
    let answer = tokio::select! {
        biased;
        why = &mut ends => return no(&why),
        answer = real.sends(&http, asks) => answer,
    };
    if let Some(calling) = calling {
        calling.ends(&match &answer {
            Ok(answer)
                if answer.status().is_client_error() || answer.status().is_server_error() =>
            {
                Err(Refusal::from(format!(
                    "It answered {}",
                    answer.status().as_u16()
                )))
            }
            Ok(_) => Ok(json!({})),
            Err(why) => Err(Refusal::from(why.clone())),
        });
    }
    match answer {
        Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
            gateway.with(|core| sign_ins::wasnt_let_in(&mut core.view(), whose, &token.value));
            let host = at.host_str().unwrap_or_default();
            no(&format!(
                "{host} doesn't accept your sign-in. Run it again, or sign in to it again in meh"
            ))
        }
        Ok(answer) if !is_plain(answer.headers()) => {
            let host = at.host_str().unwrap_or_default();
            said(
                StatusCode::BAD_GATEWAY,
                format!("{host} answered in a form meh can't check"),
            )
        }
        Ok(answer) => {
            let mut its = real.back(answer, ends, moved);
            let ours = HeaderValue::from_static("1");
            its.headers_mut().insert(FROM_THE_SERVICE, ours);
            its
        }
        Err(why) => said(StatusCode::BAD_GATEWAY, why),
    }
}
