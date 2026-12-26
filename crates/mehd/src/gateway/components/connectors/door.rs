#[cfg(test)]
mod tests;

use super::serving::{runs_there, until_its_listed};
use crate::{
    credential_proxy::{CredentialProxy, ProxyRequest, is_uncompressed, track_request_body},
    gateway::{
        Gateway, View,
        shared::{
            cut_off::{CHANGED, once_it_may_not},
            sign_ins,
        },
    },
    http_response::text_response,
    http_stream::ActivityTracker,
    mcp::Token,
    service_request::ServiceRequest,
};
use axum::{
    http::{HeaderValue, StatusCode, header::AUTHORIZATION},
    response::Response,
};
use meh_link::{
    address::is_usual,
    api::door::{AskThroughDoor, FROM_THE_SERVICE, opened_for},
    keyed::Sender,
    place,
    shared::Whose,
};
use meh_proto::{extension::ours_in, id::DeviceId};
use tokio::sync::watch;
use url::Url;

type Allowed<T> = Result<T, String>;

struct Signed {
    http: Sender,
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
    let project = runs_there(view, worker, *thread)?;
    let settings = &view.index().state;
    let now = opened_for(settings, project, *id, command)?;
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
    let http = sign_ins::guarded(view)?;
    let token = Token { word, value };
    Ok(Signed { http, token })
}

fn no(why: &str) -> Response {
    text_response(StatusCode::FORBIDDEN, why)
}

pub async fn carry(
    gateway: Gateway,
    worker: DeviceId,
    until_out: Option<watch::Receiver<()>>,
    request: ServiceRequest,
) -> Response {
    let ServiceRequest {
        target,
        method,
        headers,
        body,
    } = request;
    until_its_listed(&gateway, target.thread).await;
    let whose = Whose::Extension(target.extension);
    if let Err(why) = gateway.with(|core| may(&core.view(), worker, &target)) {
        return no(&why);
    }
    sign_ins::until_renewed(&gateway, whose).await;
    let at = Url::parse(&target.url).expect("it was just read");
    let signed = gateway.with(|core| signs(&core.view(), worker, &target, &at));
    let Signed { http, token } = match signed {
        Ok(signed) => signed,
        Err(why) => return no(&why),
    };
    let signs_in = [(AUTHORIZATION, token.header())];
    let proxy = CredentialProxy::new(&http, &at, signs_in, token.as_its_sent());
    let Some(proxy) = proxy else {
        return no("meh can't send that sign-in");
    };
    let activity = ActivityTracker::new();
    let still_may = {
        let target = target.clone();
        move |view: &View| may(view, worker, &target).map(drop)
    };
    let ends = once_it_may_not(
        gateway.clone(),
        worker,
        until_out,
        activity.clone(),
        still_may,
    );
    let mut ends = Box::pin(ends);
    let request = ProxyRequest {
        method,
        headers: &headers,
        body: track_request_body(body, &activity),
        upgrade_protocol: None,
    };
    let answer = tokio::select! {
        biased;
        why = &mut ends => return no(&why),
        answer = proxy.forward(request) => answer,
    };
    if let Ok(answer) = &answer {
        sign_ins::answered(&gateway, whose, &token.value, answer.status());
    }
    match answer {
        Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
            let host = at.host_str().unwrap_or_default();
            no(&format!(
                "{host} doesn't accept your sign-in. Run it again, or sign in to it again in meh"
            ))
        }
        Ok(answer) if !is_uncompressed(answer.headers()) => {
            let host = at.host_str().unwrap_or_default();
            text_response(
                StatusCode::BAD_GATEWAY,
                format!("{host} answered in a form meh can't check"),
            )
        }
        Ok(answer) => {
            let mut its = proxy.stream_response(answer, ends, activity);
            let ours = HeaderValue::from_static("1");
            its.headers_mut().insert(FROM_THE_SERVICE, ours);
            its
        }
        Err(why) => text_response(StatusCode::BAD_GATEWAY, why),
    }
}
