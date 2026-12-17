use super::{Core, Gateway, Result, github::GitHub, kept::Trouble};
use crate::passage::{Errand, back, said, there};
use axum::{
    body::{Body, BodyDataStream, Bytes},
    http::{HeaderMap, Method, StatusCode, header},
    response::Response,
};
use futures_core::Stream;
use meh_link::place;
use meh_proto::{id::DeviceId, pr::github_repository};
use std::{
    collections::BTreeSet,
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};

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

fn is_known(errand: &Errand) -> bool {
    let (rest, query) = (&*errand.rest, errand.query.as_deref());
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte);
    let is_plain = rest.bytes().all(plain) && !rest.contains("..");
    match (&errand.method, rest) {
        (&Method::GET, "info/refs") => {
            matches!(
                query,
                Some("service=git-upload-pack" | "service=git-receive-pack")
            )
        }
        (&Method::POST, "git-upload-pack" | "git-receive-pack") => query.is_none(),
        (&Method::GET | &Method::POST, _) => is_plain && rest.starts_with("info/lfs/"),
        _ => false,
    }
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

impl Core {
    fn works_on(&self, worker: DeviceId, repository: &str) -> bool {
        self.index.state.projects.iter().any(|(id, project)| {
            let its = project.remote.as_deref().and_then(github_repository);
            its.is_some_and(|its| its.eq_ignore_ascii_case(repository))
                && place::runs(&self.index, worker, *id).is_ok()
        })
    }

    fn may_push(&self, worker: DeviceId, names: &[String]) -> bool {
        let its = self.index.workers.get(&worker);
        let its = its.into_iter().flat_map(|info| info.branches.values());
        let its: BTreeSet<_> = its.map(String::as_str).collect();
        let mut names = names.iter().map(|name| name.strip_prefix("refs/heads/"));
        names.all(|name| name.is_some_and(|name| its.contains(name)))
    }
}

impl Gateway {
    pub fn carries(&self, worker: DeviceId, repository: &str) -> bool {
        self.0.github.token().is_some() && self.core().works_on(worker, repository)
    }

    pub async fn carry(&self, worker: DeviceId, mut errand: Errand) -> Result<Response> {
        drop(self.changing()?);
        let no = |words: &str| Ok(said(StatusCode::FORBIDDEN, words));
        if !is_known(&errand) {
            return no("meh only passes on what git asks");
        }
        if !self.core().works_on(worker, &errand.repository) {
            return no("no project here has that repository");
        }
        if errand.rest == "git-receive-pack" {
            let is_readable = !errand.headers.contains_key(header::CONTENT_ENCODING);
            let read = match is_readable {
                true => changes(errand.body).await,
                false => None,
            };
            let Some((names, body)) = read else {
                return no("meh can't tell what that would change");
            };
            let core = self.core();
            if !core.may_push(worker, &names) {
                return no("meh only pushes a thread's own branch");
            }
            for name in &names {
                let what = format!("pushed {name} to {}", errand.repository);
                self.note(&core, worker, &what, false);
            }
            errand.body = body;
        }
        Ok(self.0.github.carry(errand).await?)
    }
}

impl GitHub {
    async fn carry(&self, errand: Errand) -> std::result::Result<Response, Trouble> {
        let path = errand.path();
        let headers = there(&errand.headers);
        let is_first = errand.rest == "info/refs";
        let repository = self.now_called(&errand.repository);
        let body = reqwest::Body::wrap_stream(errand.body.into_data_stream());
        let body = (!is_first).then_some(body);
        let method = errand.method;
        let mut reply = self
            .git(method.clone(), &repository, &path, headers.clone(), body)
            .await?;
        if is_first
            && reply.status().is_redirection()
            && let Some(name) = self.renamed(&errand.repository, reply.headers(), &path)
        {
            reply = self.git(method, &name, &path, headers, None).await?;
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
        &self,
        method: Method,
        repository: &str,
        path: &str,
        headers: HeaderMap,
        body: Option<reqwest::Body>,
    ) -> std::result::Result<reqwest::Response, Trouble> {
        let token = self.token().ok_or(Trouble::SignedOut("GitHub"))?;
        let at = format!("{}/{repository}.git/{path}", self.site());
        let mut ask = self.git_client().request(method, at).headers(headers);
        ask = ask.basic_auth("x-access-token", Some(&token.0));
        if let Some(body) = body {
            ask = ask.body(body);
        }
        ask.send().await.map_err(|_| Trouble::Unreachable("GitHub"))
    }

    fn renamed(&self, before: &str, headers: &HeaderMap, path: &str) -> Option<String> {
        let to = headers.get(header::LOCATION)?.to_str().ok()?;
        let to = to.strip_prefix(self.site())?.strip_prefix('/')?;
        let to = to.strip_suffix(path)?.strip_suffix('/')?;
        let name = github_repository(&format!("https://github.com/{to}"))?;
        self.is_now_called(before, &name);
        Some(name)
    }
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

    #[test]
    fn only_what_git_asks_is_passed_on() {
        let is = |method: Method, path: &str| {
            let (rest, query) = path
                .split_once('?')
                .map_or((path, None), |(rest, query)| (rest, Some(query)));
            is_known(&Errand {
                method,
                repository: "acme/api".into(),
                rest: rest.into(),
                query: query.map(str::to_owned),
                headers: HeaderMap::new(),
                body: Body::empty(),
            })
        };
        assert!(is(Method::GET, "info/refs?service=git-upload-pack"));
        assert!(is(Method::POST, "git-receive-pack"));
        assert!(is(Method::POST, "info/lfs/objects/batch"));
        assert!(!is(Method::GET, "info/refs"));
        assert!(!is(Method::GET, "settings"));
        assert!(!is(Method::DELETE, "info/lfs/locks"));
        for path in ["info/lfs/../../../web", "info/lfs/%2e%2e/web"] {
            assert!(!is(Method::POST, path), "{path}");
        }
    }
}
