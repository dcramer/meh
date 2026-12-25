use super::{Inside, Keeper, Why, decisions::GITHUB};
use crate::{git_request::GitRequest, proxied::ENCRYPTED};
use axum::{
    body::{Body, BodyDataStream, Bytes},
    http::{Method, Request, Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Redirect, Response},
};
use futures_core::Stream;
use meh_proto::id::ThreadId;
use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::time::timeout;

const SAYS_WHAT_IT_CHANGES_WITHIN: Duration = Duration::from_secs(60);
const LARGE_FILES: &str = "info/lfs/";
const TO_PUSH: &str = "git-receive-pack";

struct Pushed {
    keeper: Arc<dyn Keeper>,
    room: ThreadId,
}

impl Drop for Pushed {
    fn drop(&mut self) {
        self.keeper.pushed(self.room);
    }
}

struct Until {
    body: BodyDataStream,
    _ends: Pushed,
}

impl Stream for Until {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.body).poll_next(context)
    }
}

fn asked_for(path: &str) -> Option<(String, String)> {
    let mut parts = path.strip_prefix('/')?.splitn(3, '/');
    let (owner, name, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    Some((format!("{owner}/{name}"), rest.to_owned()))
}

fn without_mehs_access(asked: &Uri) -> Response {
    let path = asked.path_and_query().map_or("/", |path| path.as_str());
    Redirect::temporary(&format!("https://{GITHUB}{path}")).into_response()
}

fn is_from_git(request: &GitRequest) -> bool {
    let kind = format!("application/x-{}-request", request.path);
    let said = request.headers.get(CONTENT_TYPE);
    let is_its_kind = request.method != Method::POST || said.is_some_and(|said| *said == *kind);
    request.is_allowed() && !request.path.starts_with(LARGE_FILES) && is_its_kind
}

impl Inside {
    pub async fn git(&self, request: Request<Body>) -> Response {
        let no = |why| self.refuses(GITHUB, ENCRYPTED, why).answer();
        let (parts, body) = request.into_parts();
        let Some((repository, rest)) = asked_for(parts.uri.path()) else {
            return no(Why::NotGit);
        };
        if !repository.eq_ignore_ascii_case(&self.lodger.repository) {
            let (method, uri) = (&parts.method, &parts.uri);
            let is_to_push = uri.query().is_some_and(|query| query.contains(TO_PUSH));
            return match *method == Method::GET && !is_to_push {
                true => without_mehs_access(uri),
                false => no(Why::AnotherRepository(repository)),
            };
        }
        let mut request = GitRequest::new(self.lodger.repository.clone(), &rest, parts, body);
        if !is_from_git(&request) {
            return no(Why::NotGit);
        }
        if request.is_push() {
            let changes = timeout(SAYS_WHAT_IT_CHANGES_WITHIN, request.pushed_refs()).await;
            let Ok(Some(names)) = changes else {
                return no(Why::Unclear);
            };
            if let Err(why) = self.may_push(&names) {
                return no(why);
            }
        }
        let is_push = request.is_push();
        let answer = self.keeper.proxy_git(request).await;
        if !is_push {
            return answer;
        }
        let ends = Pushed {
            keeper: self.keeper.clone(),
            room: self.lodger.thread,
        };
        answer.map(|body| {
            Body::from_stream(Until {
                body: body.into_data_stream(),
                _ends: ends,
            })
        })
    }
}
