#[cfg(test)]
mod tests;

use super::serving::{runs_there, until_its_listed};
use crate::{
    Gateway, View,
    shared::{
        sign_ins,
        stream_guard::{CHANGED, once_it_may_not},
    },
};
use axum::{
    http::{HeaderValue, StatusCode, header::AUTHORIZATION},
    response::Response,
};
use meh_daemon_common::{
    credential_proxy::{CredentialProxy, ProxyRequest, is_uncompressed, track_request_body},
    http_response::text_response,
    http_stream::ActivityTracker,
    mcp::Token,
    service_request::ServiceRequest,
};
use meh_link::{
    address::is_usual,
    api::command_proxy::{CommandProxyRequest, FROM_THE_SERVICE, opened_for},
    placement,
    scoped_http::ScopedHttpClient,
    shared::ToolOwner,
};
use meh_proto::{extension::ours_in, id::DeviceId};
use tokio::sync::watch;
use url::Url;

type AuthResult<T> = Result<T, String>;

struct SignedTarget {
    http: ScopedHttpClient,
    token: Token,
}

fn authorize_request(
    view: &View,
    worker: DeviceId,
    target: &CommandProxyRequest,
) -> AuthResult<String> {
    let CommandProxyRequest {
        thread,
        extension: id,
        command,
        opened_for: expected,
        url,
        ..
    } = target;
    let runs_for = runs_there(view, worker, *thread)?;
    let settings = &view.index().state;
    let current = opened_for(settings, runs_for, *id, command)?;
    if !placement::is_chosen(view.index(), id.as_str(), worker) {
        return Err(format!("{command} isn't for this device in meh"));
    }
    let kept = settings.extensions.get(id.as_str()).ok_or(CHANGED)?;
    let ours = ours_in(&kept.manifest)?;
    if current != *expected || !target.is_for_one_of(&ours.commands) {
        return Err(CHANGED.to_owned());
    }
    let url = Url::parse(url).map_err(|_| "that isn't an address".to_owned())?;
    let host = url.host_str().unwrap_or_default();
    let is_mcp_server_host =
        |host: &str| kept.service.as_ref().is_some_and(|svc| svc.host() == host);
    let account = ours.account.as_ref();
    let scheme = account.and_then(|account| account.word_for(host));
    let scheme = scheme.filter(|_| is_usual(&url) && !is_mcp_server_host(host));
    let scheme = scheme.map(str::to_owned);
    scheme.ok_or_else(|| format!("{host} isn't behind {command}'s sign-in"))
}

fn resolve_credentials(
    view: &View,
    worker: DeviceId,
    target: &CommandProxyRequest,
    url: &Url,
) -> AuthResult<SignedTarget> {
    let word = authorize_request(view, worker, target)?;
    let whose = ToolOwner::Extension(target.extension);
    let host = url.host_str().unwrap_or_default();
    let is_valid_or_renewable = sign_ins::can_come_back(view, whose);
    let value = sign_ins::token(&view.index().state, view.secrets(), whose);
    let value = value.filter(|_| is_valid_or_renewable);
    let value = value.ok_or_else(|| match is_valid_or_renewable {
        true => format!("meh couldn't renew your sign-in to {host}. Run it again"),
        false => format!("{host} wants you to sign in to it again in meh"),
    })?;
    let http = sign_ins::guarded(view)?;
    let token = Token { word, value };
    Ok(SignedTarget { http, token })
}

fn forbidden(reason: &str) -> Response {
    text_response(StatusCode::FORBIDDEN, reason)
}

pub async fn proxy_request(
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
    let whose = ToolOwner::Extension(target.extension);
    if let Err(reason) = gateway.with(|core| authorize_request(&core.view(), worker, &target)) {
        return forbidden(&reason);
    }
    sign_ins::until_renewed(&gateway, whose).await;
    let url = Url::parse(&target.url).expect("it was just read");
    let signed = gateway.with(|core| resolve_credentials(&core.view(), worker, &target, &url));
    let SignedTarget { http, token } = match signed {
        Ok(signed) => signed,
        Err(reason) => return forbidden(&reason),
    };
    let auth_headers = [(AUTHORIZATION, token.header())];
    let proxy = CredentialProxy::new(&http, &url, auth_headers, token.as_its_sent());
    let Some(proxy) = proxy else {
        return forbidden("meh can't send that sign-in");
    };
    let activity = ActivityTracker::new();
    let still_authorized = {
        let target = target.clone();
        move |view: &View| authorize_request(view, worker, &target).map(drop)
    };
    let cancelled = once_it_may_not(
        gateway.clone(),
        worker,
        until_out,
        activity.clone(),
        still_authorized,
    );
    let mut cancelled = Box::pin(cancelled);
    let request = ProxyRequest {
        method,
        headers: &headers,
        body: track_request_body(body, &activity),
        upgrade_protocol: None,
    };
    let response = tokio::select! {
        biased;
        reason = &mut cancelled => return forbidden(&reason),
        response = proxy.forward(request) => response,
    };
    if let Ok(response) = &response {
        sign_ins::answered(&gateway, whose, &token.value, response.status());
    }
    match response {
        Ok(response) if response.status() == StatusCode::UNAUTHORIZED => {
            let host = url.host_str().unwrap_or_default();
            forbidden(&format!(
                "{host} doesn't accept your sign-in. Run it again, or sign in to it again in meh"
            ))
        }
        Ok(response) if !is_uncompressed(response.headers()) => {
            let host = url.host_str().unwrap_or_default();
            text_response(
                StatusCode::BAD_GATEWAY,
                format!("{host} answered in a form meh can't check"),
            )
        }
        Ok(response) => {
            let mut streamed = proxy.stream_response(response, cancelled, activity);
            let marker = HeaderValue::from_static("1");
            streamed.headers_mut().insert(FROM_THE_SERVICE, marker);
            streamed
        }
        Err(reason) => text_response(StatusCode::BAD_GATEWAY, reason),
    }
}
