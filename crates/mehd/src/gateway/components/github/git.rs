use super::{
    may_act, note,
    rules::{may_push, works_on},
};
use crate::{
    gateway::{
        Gateway, Result,
        shared::{
            github::GitHub,
            trouble::{Result as Sent, Trouble},
        },
    },
    passage::{Errand, UNKNOWN, back, there},
    way::said,
};
use axum::{
    body::{Body, BodyDataStream, Bytes},
    http::{HeaderMap, Method, StatusCode, header},
    response::Response,
};
use futures_core::Stream;
use meh_proto::{id::DeviceId, remote::github_repository};
use std::{
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};

const NOT_ITS_OWN: &str = "no project here has that repository";
const MOST_ASKED: usize = 256 * 1024;

#[derive(Debug, PartialEq)]
enum Asked {
    Unfinished,
    Unclear,
    Changes(Vec<String>),
}

fn asked(sent: &[u8]) -> Asked {
    let (mut rest, mut changes) = (sent, vec![]);
    loop {
        let Some((size, after)) = rest.split_at_checked(4) else {
            return Asked::Unfinished;
        };
        let size = str::from_utf8(size).ok();
        let size = size.and_then(|size| usize::from_str_radix(size, 16).ok());
        let size = match size {
            Some(0) => return Asked::Changes(changes),
            Some(size) if size > 4 => size - 4,
            _ => return Asked::Unclear,
        };
        let Some((line, after)) = after.split_at_checked(size) else {
            return Asked::Unfinished;
        };
        rest = after;
        let line = line.split(|byte| *byte == 0).next().unwrap_or_default();
        let Ok(line) = str::from_utf8(line) else {
            return Asked::Unclear;
        };
        match line.trim_end().split(' ').collect::<Vec<_>>()[..] {
            ["shallow", _] => {}
            [old, new, name] if is_a_commit(old) && is_a_commit(new) => {
                changes.push(name.to_owned());
            }
            _ => return Asked::Unclear,
        }
    }
}

fn is_a_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

struct Again {
    first: Option<Bytes>,
    rest: BodyDataStream,
}

impl Stream for Again {
    type Item = std::result::Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.first.take() {
            Some(first) => Poll::Ready(Some(Ok(first))),
            None => Pin::new(&mut self.rest).poll_next(cx),
        }
    }
}

async fn changes(body: Body) -> Option<(Vec<String>, Body)> {
    let (mut sent, mut rest) = (vec![], body.into_data_stream());
    loop {
        match asked(&sent) {
            Asked::Changes(changes) => {
                let first = Some(sent.into());
                return Some((changes, Body::from_stream(Again { first, rest })));
            }
            Asked::Unfinished if sent.len() < MOST_ASKED => {}
            Asked::Unfinished | Asked::Unclear => return None,
        }
        let next = poll_fn(|cx| Pin::new(&mut rest).poll_next(cx)).await;
        sent.extend_from_slice(&next?.ok()?);
    }
}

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
    if errand.rest == "git-receive-pack" {
        let is_readable = !errand.headers.contains_key(header::CONTENT_ENCODING);
        let read = match is_readable {
            true => changes(std::mem::take(&mut errand.body)).await,
            false => None,
        };
        let Some((names, body)) = read else {
            return no("meh can't tell what that would change");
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
        errand.body = body;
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
        StatusCode::UNAUTHORIZED => {
            said(StatusCode::FORBIDDEN, "GitHub wants you to sign in again")
        }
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
    let mut ask = github.git_client().request(method, at).headers(headers);
    ask = ask.basic_auth("x-access-token", Some(&token.0));
    if let Some(body) = body {
        ask = ask.body(body);
    }
    ask.send().await.map_err(|_| Trouble::Unreachable("GitHub"))
}

fn renamed(github: &GitHub, before: &str, headers: &HeaderMap, path: &str) -> Option<String> {
    let to = headers.get(header::LOCATION)?.to_str().ok()?;
    let to = to.strip_prefix(github.site())?.strip_prefix('/')?;
    let to = to.strip_suffix(path)?.strip_suffix('/')?;
    let name = github_repository(&format!("https://github.com/{to}"))?;
    github.is_now_called(before, &name);
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> String {
        format!("{:04x}{text}", text.len() + 4)
    }

    #[test]
    fn what_a_push_would_change_is_read_before_its_sent() {
        let (old, new) = ("0".repeat(40), "a".repeat(40));
        let one = line(&format!(
            "{old} {new} refs/heads/meh/fix\0 report-status agent=git"
        ));
        let two = line(&format!("{old} {new} refs/heads/main\n"));
        let both = format!("{one}{two}0000PACK…");
        let names =
            |names: &[&str]| Asked::Changes(names.iter().map(ToString::to_string).collect());
        assert_eq!(
            asked(both.as_bytes()),
            names(&["refs/heads/meh/fix", "refs/heads/main"])
        );
        assert_eq!(asked(b"0000"), names(&[]));
        let shallow = format!("{}{one}0000", line(&format!("shallow {new}")));
        assert_eq!(asked(shallow.as_bytes()), names(&["refs/heads/meh/fix"]));
        for end in 0..one.len() + two.len() {
            assert_eq!(asked(&both.as_bytes()[..end]), Asked::Unfinished, "{end}");
        }
        for odd in ["zzzz", "0004", "0001", &line("push-cert\0 agent=git")] {
            assert_eq!(asked(odd.as_bytes()), Asked::Unclear, "{odd}");
        }
    }
}
