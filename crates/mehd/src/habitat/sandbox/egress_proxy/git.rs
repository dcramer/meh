use super::{BlockReason, ProxyHost, ProxyState, policy::GITHUB};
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

const PUSH_PARSE_TIMEOUT: Duration = Duration::from_secs(60);
const LFS_PATH_PREFIX: &str = "info/lfs/";
const RECEIVE_PACK_SERVICE: &str = "git-receive-pack";

struct PushNotifyGuard {
    host: Arc<dyn ProxyHost>,
    thread: ThreadId,
}

impl Drop for PushNotifyGuard {
    fn drop(&mut self) {
        self.host.on_git_push(self.thread);
    }
}

struct PushResponseStream {
    body: BodyDataStream,
    _notify_guard: PushNotifyGuard,
}

impl Stream for PushResponseStream {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.body).poll_next(context)
    }
}

fn parse_repo_path(path: &str) -> Option<(String, String)> {
    let mut parts = path.strip_prefix('/')?.splitn(3, '/');
    let (owner, name, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    Some((format!("{owner}/{name}"), rest.to_owned()))
}

fn redirect_to_https_github(uri: &Uri) -> Response {
    let path = uri.path_and_query().map_or("/", |path| path.as_str());
    Redirect::temporary(&format!("https://{GITHUB}{path}")).into_response()
}

fn is_allowed_git_request(request: &GitRequest) -> bool {
    let expected_type = format!("application/x-{}-request", request.path);
    let content_type = request.headers.get(CONTENT_TYPE);
    let valid_type = request.method != Method::POST
        || content_type.is_some_and(|header| *header == *expected_type);
    request.is_allowed() && !request.path.starts_with(LFS_PATH_PREFIX) && valid_type
}

impl ProxyState {
    pub async fn handle_git_request(&self, request: Request<Body>) -> Response {
        let block = |why| self.record_blocked(GITHUB, ENCRYPTED, why).into_response();
        let (parts, body) = request.into_parts();
        let Some((repository, rest)) = parse_repo_path(parts.uri.path()) else {
            return block(BlockReason::NotGit);
        };
        if !repository.eq_ignore_ascii_case(&self.config.repository) {
            let (method, uri) = (&parts.method, &parts.uri);
            let is_push_discovery = uri
                .query()
                .is_some_and(|query| query.contains(RECEIVE_PACK_SERVICE));
            return match *method == Method::GET && !is_push_discovery {
                true => redirect_to_https_github(uri),
                false => block(BlockReason::AnotherRepository(repository)),
            };
        }
        let mut request = GitRequest::new(self.config.repository.clone(), &rest, parts, body);
        if !is_allowed_git_request(&request) {
            return block(BlockReason::NotGit);
        }
        if request.is_push() {
            let parsed = timeout(PUSH_PARSE_TIMEOUT, request.pushed_refs()).await;
            let Ok(Some(ref_names)) = parsed else {
                return block(BlockReason::UnreadablePushRefs);
            };
            if let Err(why) = self.check_push_refs(&ref_names) {
                return block(why);
            }
        }
        let is_push = request.is_push();
        let response = self.host.proxy_git(request).await;
        if !is_push {
            return response;
        }
        let notify_guard = PushNotifyGuard {
            host: self.host.clone(),
            thread: self.config.thread,
        };
        response.map(|body| {
            Body::from_stream(PushResponseStream {
                body: body.into_data_stream(),
                _notify_guard: notify_guard,
            })
        })
    }
}
