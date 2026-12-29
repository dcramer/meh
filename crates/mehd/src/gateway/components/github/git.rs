use super::{
    may_act, note,
    rules::{may_push, works_on},
};
use crate::gateway::{
    Gateway, Result, View,
    shared::{
        cut_off::{CHANGED, once_it_may_not},
        error::{Error, Result as Sent},
        github::{GitHub, whose},
        sign_ins,
    },
};
use axum::{
    body::Body,
    http::{HeaderMap, Method, StatusCode, header},
    response::Response,
};
use meh_daemon_common::{
    git_request::{GitRequest, NOT_ALLOWED, UNREADABLE_PUSH, forward_response, request_headers},
    http_response::text_response,
    http_stream::{ActivityTracker, StreamRewriter, cancel_on, rewrite_stream},
};
use meh_link::api::Hidden;
use meh_proto::{id::DeviceId, remote::github_repository};
use tokio::sync::watch;
use url::Url;

const NOT_LET_IN: &str =
    "GitHub doesn't accept your sign-in. Run it again, or sign in to it again in meh";
const NOT_ITS_OWN: &str = "no project here has that repository";

const LONGEST_BRANCH: usize = 250;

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
    mut request: GitRequest,
) -> Result<Response> {
    may_act(&gateway, worker)?;
    if !request.is_allowed() {
        return Ok(no(NOT_ALLOWED));
    }
    let began_as = gateway.with(|core| account(&core.view()));
    let repository = request.repository.clone();
    let may = move |view: &View| {
        view.still_works().map_err(|error| error.to_string())?;
        if !works_on(view.index(), worker, &repository) {
            return Err(NOT_ITS_OWN.to_owned());
        }
        let is_the_same = account(view) == began_as;
        is_the_same.then_some(()).ok_or_else(|| CHANGED.to_owned())
    };
    let activity = ActivityTracker::new();
    let passes = |body: Body| {
        rewrite_stream(
            body.into_data_stream(),
            StreamRewriter::default(),
            activity.clone(),
        )
    };
    request.body = passes(request.body);
    let ends = once_it_may_not(
        gateway.clone(),
        worker,
        until_out,
        activity.clone(),
        may.clone(),
    );
    let mut ends = Box::pin(ends);
    let answer = passes_on(&gateway, worker, request, may);
    let answer = tokio::select! {
        biased;
        why = &mut ends => return Ok(no(&why)),
        answer = answer => match answer? {
            Ok(answer) => answer,
            Err(why) => return Ok(no(&why)),
        },
    };
    let (parts, body) = answer.into_parts();
    Ok(Response::from_parts(parts, cancel_on(ends, passes(body))))
}

pub fn has_pushed(
    gateway: &Gateway,
    worker: DeviceId,
    repository: &str,
    branch: &str,
) -> Result<()> {
    may_act(gateway, worker)?;
    let its = github_repository(&format!("https://github.com/{repository}"));
    let is_plain = (1..=LONGEST_BRANCH).contains(&branch.len())
        && !branch.contains(|c: char| c.is_control() || c.is_whitespace());
    if its.as_deref() != Some(repository) || !is_plain {
        return Err(Error::Refused("that's no branch on GitHub".into()).into());
    }
    let did = format!("says it pushed refs/heads/{branch} to {repository} with its own git");
    note(gateway, worker, &[did]);
    Ok(())
}

fn no(words: &str) -> Response {
    text_response(StatusCode::FORBIDDEN, words)
}

async fn passes_on(
    gateway: &Gateway,
    worker: DeviceId,
    mut request: GitRequest,
    may: impl Fn(&View) -> Allowed<()>,
) -> Result<Allowed<Response>> {
    sign_ins::until_renewed(gateway, whose()).await;
    let pushes = match request.is_push() {
        true => match request.pushed_refs().await {
            Some(names) => names,
            None => return Ok(Err(UNREADABLE_PUSH.to_owned())),
        },
        false => vec![],
    };
    may_act(gateway, worker)?;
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
    if request.is_push() {
        let repository = &request.repository;
        let pushed = pushes.iter();
        let pushed = pushed.map(|name| format!("pushed {name} to {repository}"));
        note(gateway, worker, &pushed.collect::<Vec<_>>());
    }
    Ok(Ok(sends(&github, &token, request).await?))
}

async fn sends(github: &GitHub, token: &Hidden, request: GitRequest) -> Sent<Response> {
    let path = request.path_and_query();
    let headers = request_headers(&request.headers);
    let is_first = request.path == "info/refs";
    let repository = github.now_called(&request.repository);
    let body = reqwest::Body::wrap_stream(request.body.into_data_stream());
    let body = (!is_first).then_some(body);
    let method = request.method;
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
        && let Some(name) = renamed(github, &request.repository, reply.headers(), &path)
    {
        reply = git(github, token, method, &name, &path, headers, None).await?;
    }
    Ok(match reply.status() {
        StatusCode::UNAUTHORIZED => text_response(StatusCode::FORBIDDEN, NOT_LET_IN),
        status if status.is_redirection() => text_response(
            StatusCode::BAD_GATEWAY,
            "GitHub says that repository moved. Change its address in git",
        ),
        _ => forward_response(reply),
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
    let unreachable = || Error::Unreachable("GitHub");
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
