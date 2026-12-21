#[cfg(test)]
mod tests;

use super::serving::{called, runs_there, until_its_listed};
use crate::{
    connectors::calling::Calling,
    gateway::{Gateway, View, shared::sign_ins},
    internet::is_usual,
    mcp::{Hidden, Refusal, Token},
    store::connector_calls,
    streamed::{Moved, Replacing, passed_on, until},
    way::{ThroughDoor, said},
};
use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
        header::{
            ACCEPT_ENCODING, AUTHORIZATION, CONNECTION, CONTENT_ENCODING, COOKIE, EXPECT, HOST,
            PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, SET_COOKIE, TE, TRAILER, TRANSFER_ENCODING,
            UPGRADE,
        },
    },
    response::{IntoResponse, Response},
};
use meh_link::{
    api::{
        calls::Call,
        door::{AskThroughDoor, FROM_THE_SERVICE, opened_for},
    },
    shared::Whose,
};
use meh_proto::{extension::ours_in, id::DeviceId};
use serde_json::json;
use std::time::Duration;
use tokio::sync::watch;
use url::Url;

const CHANGED: &str = "that changed in meh while this ran. Run it again";
const MEHS_OWN: &str = "meh-";
const QUIET_FOR: Duration = Duration::from_secs(30 * 60);
const PLAIN: &str = "identity";
const NEVER_THERE: [HeaderName; 13] = [
    AUTHORIZATION,
    CONNECTION,
    COOKIE,
    EXPECT,
    HOST,
    PROXY_AUTHORIZATION,
    TE,
    TRAILER,
    TRANSFER_ENCODING,
    UPGRADE,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    HeaderName::from_static("traceparent"),
];
const NEVER_BACK: [HeaderName; 9] = [
    CONNECTION,
    PROXY_AUTHENTICATE,
    SET_COOKIE,
    TRAILER,
    TRANSFER_ENCODING,
    UPGRADE,
    HeaderName::from_static("alt-svc"),
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("strict-transport-security"),
];

type Allowed<T> = Result<T, String>;

struct Asks {
    http: reqwest::Client,
    token: Token,
}

fn without(headers: &HeaderMap, never: &[HeaderName]) -> HeaderMap {
    let mut left = headers.clone();
    let named = headers.get_all(CONNECTION).iter();
    let named = named.filter_map(|value| value.to_str().ok());
    for name in named.flat_map(|names| names.split(',')) {
        left.remove(name.trim());
    }
    never.iter().for_each(|name| drop(left.remove(name)));
    let mehs = left
        .keys()
        .filter(|name| name.as_str().starts_with(MEHS_OWN));
    let mehs: Vec<_> = mehs.cloned().collect();
    mehs.iter().for_each(|name| drop(left.remove(name)));
    left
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
    let now = opened_for(settings, *id, command)?;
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

fn asks(view: &View, worker: DeviceId, asked: &AskThroughDoor, at: &Url) -> Allowed<Asks> {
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
    Ok(Asks { http, token })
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

fn changes_something(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn what_it_does(method: &Method, at: &Url) -> String {
    let host = at.host_str().unwrap_or_default();
    format!("{method} {host}{}", at.path())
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
    let asks = gateway.with(|core| asks(&core.view(), worker, &asked, &at));
    let Asks { http, token } = match asks {
        Ok(asks) => asks,
        Err(why) => return no(&why),
    };
    let hidden = Hidden::new([], Some(&token));
    let keeps = |call: &Call| {
        called(&gateway, whose, |db| {
            connector_calls::put_change(db, whose, call)
        });
    };
    let calling = changes_something(&method).then(|| {
        let named = json!({"name": what_it_does(&method, &at)});
        Calling::begins(asked.thread, &named, hidden, keeps)
    });
    let moved = Moved::now();
    let body = passed_on_if_any(body, &moved);
    let ends = closes(
        gateway.clone(),
        worker,
        asked.clone(),
        until_out,
        moved.clone(),
    );
    let mut ends = Box::pin(ends);
    let answer = tokio::select! {
        biased;
        why = &mut ends => return no(&why),
        answer = sends(&http, &token, method, &at, &headers, body) => answer,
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
            gateway.with(|core| wasnt_let_in(&mut core.view(), whose, &token));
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
        Ok(answer) => back(answer, &token, ends, moved),
        Err(why) => said(StatusCode::BAD_GATEWAY, why),
    }
}

fn wasnt_let_in(view: &mut View, whose: Whose, token: &Token) {
    let now = sign_ins::token(&view.index().state, view.secrets(), whose);
    if now.is_some_and(|now| now == token.value) {
        sign_ins::was_refused(view, whose);
    }
}

fn is_plain(headers: &HeaderMap) -> bool {
    let mut all = headers.get_all(CONTENT_ENCODING).iter();
    all.all(|it| it.as_bytes().eq_ignore_ascii_case(PLAIN.as_bytes()))
}

fn passed_on_if_any(body: Body, moved: &Moved) -> Option<reqwest::Body> {
    let has_a_body = !axum::body::HttpBody::is_end_stream(&body);
    has_a_body.then(|| {
        let body = passed_on(body.into_data_stream(), Replacing::default(), moved.clone());
        reqwest::Body::wrap_stream(body.into_data_stream())
    })
}

async fn sends(
    http: &reqwest::Client,
    token: &Token,
    method: Method,
    at: &Url,
    headers: &HeaderMap,
    body: Option<reqwest::Body>,
) -> Allowed<reqwest::Response> {
    let mut headers = without(headers, &NEVER_THERE);
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static(PLAIN));
    let ask = http
        .request(method, at.clone())
        .headers(headers)
        .header(AUTHORIZATION, token.header());
    let ask = match body {
        Some(body) => ask.body(body),
        None => ask,
    };
    let host = at.host_str().unwrap_or_default();
    ask.send().await.map_err(|error| {
        tracing::warn!("exception.message" = %error.without_url(), "couldn't pass on what a command asked");
        format!("couldn't reach {host}")
    })
}

fn back(
    answer: reqwest::Response,
    token: &Token,
    ends: impl Future<Output = String> + Send + 'static,
    moved: Moved,
) -> Response {
    let status = answer.status();
    let mut headers = without(answer.headers(), &NEVER_BACK);
    let hides = Replacing::secrets(token.as_its_sent());
    for value in headers.values_mut() {
        if let Ok(clean) = HeaderValue::from_bytes(&hides.whole(value.as_bytes())) {
            *value = clean;
        }
    }
    headers.insert(FROM_THE_SERVICE, HeaderValue::from_static("1"));
    let body = until(ends, passed_on(answer.bytes_stream(), hides, moved));
    (status, headers, body).into_response()
}
