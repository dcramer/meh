use super::{
    may_act, note,
    rules::{may_push, works_on},
};
use crate::{
    gateway::{
        Gateway, Result, View,
        shared::{
            cut_off::{CHANGED, once_it_may_not},
            github::{GitHub, whose},
            sign_ins,
            trouble::{Result as Sent, Trouble},
        },
    },
    passage::{Errand, UNCLEAR, UNKNOWN, back, there},
    streamed::{Moved, Replacing, passed_on, until},
    way::said,
};
use axum::{
    body::Body,
    http::{HeaderMap, Method, StatusCode, header},
    response::Response,
};
use meh_link::api::Hidden;
use meh_proto::{id::DeviceId, remote::github_repository};
use tokio::sync::watch;
use url::Url;

const NOT_LET_IN: &str =
    "GitHub doesn't accept your sign-in. Run it again, or sign in to it again in meh";
const NOT_ITS_OWN: &str = "no project here has that repository";

type Allowed<T> = std::result::Result<T, String>;

pub fn carries(gateway: &Gateway, worker: DeviceId, repository: &str) -> bool {
    gateway.with(|core| {
        let view = core.view();
        view.github().is_signed_in() && works_on(view.index(), worker, repository)
    })
}

fn account(view: &View) -> Option<String> {
    let id = whose().extension()?;
    view.index().state.drawn_for(id)
}

pub async fn carry(
    gateway: Gateway,
    worker: DeviceId,
    until_out: Option<watch::Receiver<()>>,
    mut errand: Errand,
) -> Result<Response> {
    may_act(&gateway, worker)?;
    if !errand.is_known() {
        return Ok(no(UNKNOWN));
    }
    let began_as = gateway.with(|core| account(&core.view()));
    let repository = errand.repository.clone();
    let may = move |view: &View| {
        view.still_works().map_err(|error| error.to_string())?;
        if !works_on(view.index(), worker, &repository) {
            return Err(NOT_ITS_OWN.to_owned());
        }
        let is_the_same = account(view) == began_as;
        is_the_same.then_some(()).ok_or_else(|| CHANGED.to_owned())
    };
    let moved = Moved::now();
    let passes =
        |body: Body| passed_on(body.into_data_stream(), Replacing::default(), moved.clone());
    errand.body = passes(errand.body);
    let ends = once_it_may_not(
        gateway.clone(),
        worker,
        until_out,
        moved.clone(),
        may.clone(),
    );
    let mut ends = Box::pin(ends);
    let answer = passes_on(&gateway, worker, errand, may);
    let answer = tokio::select! {
        biased;
        why = &mut ends => return Ok(no(&why)),
        answer = answer => match answer? {
            Ok(answer) => answer,
            Err(why) => return Ok(no(&why)),
        },
    };
    let (parts, body) = answer.into_parts();
    Ok(Response::from_parts(parts, until(ends, passes(body))))
}

fn no(words: &str) -> Response {
    said(StatusCode::FORBIDDEN, words)
}

async fn passes_on(
    gateway: &Gateway,
    worker: DeviceId,
    mut errand: Errand,
    may: impl Fn(&View) -> Allowed<()>,
) -> Result<Allowed<Response>> {
    sign_ins::until_renewed(gateway, whose()).await;
    let pushes = match errand.is_a_push() {
        true => match errand.would_change().await {
            Some(names) => names,
            None => return Ok(Err(UNCLEAR.to_owned())),
        },
        false => vec![],
    };
    let caller = may_act(gateway, worker)?;
    let allowed = gateway.with(|core| {
        let view = core.view();
        may(&view)?;
        if !may_push(view.index(), worker, &pushes) {
            return Err("meh only pushes a thread's own branch".to_owned());
        }
        Ok((view.github().clone(), view.github().token()))
    });
    let (github, token) = match allowed {
        Ok((github, token)) => (github, token?),
        Err(why) => return Ok(Err(why)),
    };
    if errand.is_a_push() {
        let repository = &errand.repository;
        let pushed = pushes.iter();
        let pushed = pushed.map(|name| format!("pushed {name} to {repository}"));
        note(gateway, &caller, &pushed.collect::<Vec<_>>());
    }
    Ok(Ok(sends(&github, &token, errand).await?))
}

async fn sends(github: &GitHub, token: &Hidden, errand: Errand) -> Sent<Response> {
    let path = errand.path();
    let headers = there(&errand.headers);
    let is_first = errand.rest == "info/refs";
    let repository = github.now_called(&errand.repository);
    let body = reqwest::Body::wrap_stream(errand.body.into_data_stream());
    let body = (!is_first).then_some(body);
    let method = errand.method;
    let mut reply = git(
        github,
        token,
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
        reply = git(github, token, method, &name, &path, headers, None).await?;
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
    token: &Hidden,
    method: Method,
    repository: &str,
    path: &str,
    headers: HeaderMap,
    body: Option<reqwest::Body>,
) -> Sent<reqwest::Response> {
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
    github.answered_with(token, reply.status());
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
