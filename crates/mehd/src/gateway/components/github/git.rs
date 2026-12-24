use super::{
    may_act, note,
    rules::{may_push, works_on},
};
use crate::{
    gateway::{
        Gateway, Result,
        shared::{
            github::{GitHub, whose},
            sign_ins,
            trouble::{Result as Sent, Trouble},
        },
    },
    passage::{Errand, UNCLEAR, UNKNOWN, back, there},
    way::said,
};
use axum::{
    http::{HeaderMap, Method, StatusCode, header},
    response::Response,
};
use meh_proto::{id::DeviceId, remote::github_repository};
use url::Url;

const NOT_LET_IN: &str =
    "GitHub doesn't accept your sign-in. Run it again, or sign in to it again in meh";
const NOT_ITS_OWN: &str = "no project here has that repository";

pub fn carries(gateway: &Gateway, worker: DeviceId, repository: &str) -> bool {
    gateway.with(|core| {
        let view = core.view();
        view.github().is_signed_in() && works_on(view.index(), worker, repository)
    })
}

pub async fn carry(gateway: &Gateway, worker: DeviceId, mut errand: Errand) -> Result<Response> {
    may_act(gateway, worker)?;
    let no = |words: &str| Ok(said(StatusCode::FORBIDDEN, words));
    if !errand.is_known() {
        return no(UNKNOWN);
    }
    let its = |errand: &Errand| {
        gateway.with(|core| {
            let view = core.view();
            works_on(view.index(), worker, &errand.repository).then(|| view.github().clone())
        })
    };
    let Some(github) = its(&errand) else {
        return no(NOT_ITS_OWN);
    };
    sign_ins::until_renewed(gateway, whose()).await;
    if errand.is_a_push() {
        let Some(names) = errand.would_change().await else {
            return no(UNCLEAR);
        };
        let caller = may_act(gateway, worker)?;
        if its(&errand).is_none() {
            return no(NOT_ITS_OWN);
        }
        if !gateway.with(|core| may_push(core.view().index(), worker, &names)) {
            return no("meh only pushes a thread's own branch");
        }
        let repository = &errand.repository;
        let pushed = names.iter();
        let pushed = pushed.map(|name| format!("pushed {name} to {repository}"));
        note(gateway, &caller, &pushed.collect::<Vec<_>>());
    }
    Ok(sends(&github, errand).await?)
}

async fn sends(github: &GitHub, errand: Errand) -> Sent<Response> {
    let path = errand.path();
    let headers = there(&errand.headers);
    let is_first = errand.rest == "info/refs";
    let repository = github.now_called(&errand.repository);
    let body = reqwest::Body::wrap_stream(errand.body.into_data_stream());
    let body = (!is_first).then_some(body);
    let method = errand.method;
    let mut reply = git(
        github,
        method.clone(),
        &repository,
        &path,
        headers.clone(),
        body,
    )
    .await?;
    if is_first
        && reply.status().is_redirection()
        && let Some(name) = renamed(github, &errand.repository, reply.headers(), &path)
    {
        reply = git(github, method, &name, &path, headers, None).await?;
    }
    Ok(match reply.status() {
        StatusCode::UNAUTHORIZED => said(StatusCode::FORBIDDEN, NOT_LET_IN),
        status if status.is_redirection() => said(
            StatusCode::BAD_GATEWAY,
            "GitHub says that repository moved. Change its address in git",
        ),
        _ => back(reply),
    })
}

async fn git(
    github: &GitHub,
    method: Method,
    repository: &str,
    path: &str,
    headers: HeaderMap,
    body: Option<reqwest::Body>,
) -> Sent<reqwest::Response> {
    let token = github.token()?;
    let at = format!("{}/{repository}.git/{path}", github.site());
    let unreachable = || Trouble::Unreachable("GitHub");
    let site = Url::parse(github.site()).map_err(|_| unreachable())?;
    let sender = github.git_sender();
    let keyed = sender.with_basic(&site, "x-access-token", &token.0);
    let keyed = keyed.map_err(|_| unreachable())?;
    let mut ask = sender.client().request(method, at).headers(headers);
    if let Some(body) = body {
        ask = ask.body(body);
    }
    let reply = keyed.sends(ask).await.map_err(|_| unreachable())?;
    github.answered_with(&token, reply.status());
    Ok(reply)
}

fn renamed(github: &GitHub, before: &str, headers: &HeaderMap, path: &str) -> Option<String> {
    let to = headers.get(header::LOCATION)?.to_str().ok()?;
    let to = to.strip_prefix(github.site())?.strip_prefix('/')?;
    let to = to.strip_suffix(path)?.strip_suffix('/')?;
    let name = github_repository(&format!("https://github.com/{to}"))?;
    github.is_now_called(before, &name);
    Some(name)
}
