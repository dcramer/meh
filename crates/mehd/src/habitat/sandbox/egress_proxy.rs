mod env;
mod forward;
mod git;
mod keys;
mod models;
mod policy;
#[cfg(test)]
mod tests;
mod tunnel;

use crate::{
    adapter::Reply,
    gateway_client::GatewayClient,
    harness::model_service::{GetsToItsModels, ModelService},
    proxied::{self, Asked, ODD, Target, is_key, key_for},
};
use axum::{
    body::Body,
    http::{
        HeaderValue, Method, Request, StatusCode,
        header::{PROXY_AUTHENTICATE, PROXY_AUTHORIZATION},
    },
    response::Response,
};
use hyper::{body::Incoming, service::service_fn, upgrade::OnUpgrade};
use hyper_util::rt::TokioIo;
pub use keys::ProxyKeys;
use meh_daemon_common::{
    git_request::GitRequest,
    http_response::text_response,
    internet::{Internet, Unreached},
};
use meh_link::dns_guard;
use meh_proto::id::{ProfileId, ThreadId};
use policy::GITHUB;
pub use policy::{BlockReason, BlockedRequest};
use std::{
    collections::HashSet,
    convert::Infallible,
    future::poll_fn,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream, UnixListener},
    sync::Semaphore,
    task::{AbortHandle, JoinSet},
    time::sleep,
};

const MAX_CONCURRENT_CONNECTIONS: usize = 128;
const SERVICE_UNAVAILABLE_RESPONSE: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";
const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(200);
const HTTP_PORT: u16 = 80;

pub trait ProxyHost: Send + Sync {
    fn gateway_client(&self) -> Option<GatewayClient> {
        None
    }
    fn branch(&self, thread: ThreadId) -> Option<String>;
    fn model_key(&self, profile: ProfileId) -> Reply<'_, String>;
    fn model_key_expired(&self, _profile: ProfileId) -> bool {
        false
    }
    fn on_blocked(&self, thread: ThreadId, blocked: BlockedRequest);
    fn on_git_push(&self, thread: ThreadId);

    fn proxy_git(
        &self,
        request: GitRequest,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(async move {
            match self.gateway_client() {
                Some(gateway_client) => gateway_client.proxy_git(request).await,
                None => {
                    let why = "this device isn't connected to the gateway";
                    text_response(StatusCode::BAD_GATEWAY, why)
                }
            }
        })
    }
}

pub struct EgressProxyConfig {
    pub dev_server_port: Option<u16>,
    pub thread: ThreadId,
    pub profile: ProfileId,
    pub repository: String,
    pub models: GetsToItsModels,
}

pub enum ProxyListener {
    Unix(UnixListener),
    Tcp(TcpListener),
}

trait ProxyStream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> ProxyStream for T {}

impl ProxyListener {
    fn poll_accept(&self, context: &mut Context<'_>) -> Poll<io::Result<Box<dyn ProxyStream>>> {
        match self {
            Self::Unix(listener) => {
                let accepted = ready!(listener.poll_accept(context));
                Poll::Ready(accepted.map(|(stream, _)| Box::new(stream) as _))
            }
            Self::Tcp(listener) => {
                let (stream, _) = ready!(listener.poll_accept(context))?;
                let _ = stream.set_nodelay(true);
                Poll::Ready(Ok(Box::new(stream)))
            }
        }
    }
}

struct ListenerSlot(Mutex<Option<ProxyListener>>);

impl ListenerSlot {
    async fn accept(&self) -> io::Result<Box<dyn ProxyStream>> {
        poll_fn(|context| match &*self.0.lock().unwrap() {
            Some(listener) => listener.poll_accept(context),
            None => Poll::Pending,
        })
        .await
    }

    fn close(&self) {
        self.0.lock().unwrap().take();
    }
}

pub struct EgressProxy {
    state: Arc<ProxyState>,
    listener: Arc<ListenerSlot>,
    accept_task: AbortHandle,
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.accept_task.abort();
        self.listener.close();
    }
}

struct ProxyState {
    config: EgressProxyConfig,
    host: Arc<dyn ProxyHost>,
    internet: Internet,
    secret: Option<String>,
    placeholder: String,
    blocked: Mutex<HashSet<BlockedRequest>>,
}

enum UpgradeAction {
    ServeHttp(String),
    Tunnel(Box<dyn ProxyStream>),
}

type PendingUpgrade = Mutex<Option<(OnUpgrade, UpgradeAction)>>;

enum Handler<'a> {
    Git,
    Models(&'a ModelService),
}

impl EgressProxy {
    pub fn start(
        listener: ProxyListener,
        config: EgressProxyConfig,
        keys: ProxyKeys,
        host: Arc<dyn ProxyHost>,
        internet: Internet,
    ) -> Self {
        let secret = match listener {
            ProxyListener::Unix(_) => None,
            ProxyListener::Tcp(_) => Some(keys.secret),
        };
        let state = Arc::new(ProxyState {
            config,
            host,
            internet,
            secret,
            placeholder: keys.placeholder,
            blocked: Mutex::default(),
        });
        let listener = Arc::new(ListenerSlot(Mutex::new(Some(listener))));
        let accept_task = tokio::spawn(state.clone().accept_loop(listener.clone()));
        Self {
            state,
            listener,
            accept_task: accept_task.abort_handle(),
        }
    }

    pub fn config(&self) -> &EgressProxyConfig {
        &self.state.config
    }

    pub fn placeholder(&self) -> &str {
        &self.state.placeholder
    }
}

fn proxy_auth_required_response() -> Response {
    let status = StatusCode::PROXY_AUTHENTICATION_REQUIRED;
    let mut response = text_response(status, "this needs the secret of the sandbox it's for");
    let header = HeaderValue::from_static("Basic realm=\"meh\"");
    response.headers_mut().insert(PROXY_AUTHENTICATE, header);
    response
}

impl ProxyState {
    async fn accept_loop(self: Arc<Self>, listener: Arc<ListenerSlot>) {
        let (mut active, permits) = (
            JoinSet::new(),
            Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS)),
        );
        loop {
            tokio::select! {
                accepted = listener.accept() => match (accepted, permits.clone().try_acquire_owned()) {
                    (Ok(stream), Ok(permit)) => {
                        let task = self.clone().serve_connection(stream, None);
                        active.spawn(async move {
                            task.await;
                            drop(permit);
                        });
                    }
                    (Ok(mut stream), Err(_)) => drop(stream.write_all(SERVICE_UNAVAILABLE_RESPONSE).await),
                    (Err(_), _) => sleep(ACCEPT_RETRY_DELAY).await,
                },
                Some(_) = active.join_next() => {}
            }
        }
    }

    fn serve_connection(
        self: Arc<Self>,
        stream: Box<dyn ProxyStream>,
        tunnel_host: Option<String>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async move {
            let pending = Arc::new(PendingUpgrade::default());
            let service = service_fn(|request| {
                let (state, tunnel_host, pending) =
                    (self.clone(), tunnel_host.clone(), pending.clone());
                async move {
                    let response = state
                        .handle_request(tunnel_host.as_deref(), &pending, request)
                        .await;
                    Ok::<_, Infallible>(response)
                }
            });
            let conn = proxied::server().serve_connection(TokioIo::new(stream), service);
            if conn.with_upgrades().await.is_err() {
                return;
            }
            let Some((on_upgrade, action)) = pending.lock().unwrap().take() else {
                return;
            };
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let client: Box<dyn ProxyStream> = Box::new(TokioIo::new(upgraded));
            match action {
                UpgradeAction::ServeHttp(host) => self.serve_connection(client, Some(host)).await,
                UpgradeAction::Tunnel(upstream) => {
                    tunnel::relay_bidirectional(client, upstream).await
                }
            }
        })
    }

    fn is_authorized(&self, request: &Request<Incoming>) -> bool {
        let Some(secret) = &self.secret else {
            return true;
        };
        let header = request.headers().get(PROXY_AUTHORIZATION);
        header.is_some_and(|header| is_key(header.as_bytes(), &key_for(secret)))
    }

    async fn handle_request(
        &self,
        tunnel_host: Option<&str>,
        pending: &PendingUpgrade,
        mut request: Request<Incoming>,
    ) -> Response {
        if tunnel_host.is_none() && !self.is_authorized(&request) {
            return proxy_auth_required_response();
        }
        let mode = tunnel_host.map_or(Asked::OfAProxy, Asked::Within);
        let target = match Target::of(&request, mode) {
            Ok(to) if to.is_encrypted => return text_response(StatusCode::BAD_REQUEST, ODD),
            Ok(to) => to,
            Err(why) => return text_response(StatusCode::BAD_REQUEST, why),
        };
        let handler = self.route_handler(&target);
        if request.method() == Method::CONNECT {
            let action = match handler {
                Some(_) => Ok(UpgradeAction::ServeHttp(target.host)),
                None => self
                    .connect_upstream(&target)
                    .await
                    .map(|upstream| UpgradeAction::Tunnel(Box::new(upstream))),
            };
            return match action {
                Ok(action) => {
                    let on_upgrade = hyper::upgrade::on(&mut request);
                    *pending.lock().unwrap() = Some((on_upgrade, action));
                    Response::default()
                }
                Err(blocked) => blocked,
            };
        }
        match handler {
            Some(Handler::Git) => self.handle_git_request(request.map(Body::new)).await,
            Some(Handler::Models(service)) => {
                self.handle_model_request(service, pending, request).await
            }
            None => self.forward_http_request(&target, request).await,
        }
    }

    fn route_handler(&self, target: &Target) -> Option<Handler<'_>> {
        let models = match &self.config.models {
            GetsToItsModels::ThroughMeh { service, .. } => Some(service),
            GetsToItsModels::Itself { .. } => None,
        };
        match &*target.host {
            _ if target.port != HTTP_PORT => None,
            GITHUB => Some(Handler::Git),
            host => models
                .filter(|service| service.host == host)
                .map(Handler::Models),
        }
    }

    async fn connect_upstream(&self, target: &Target) -> Result<TcpStream, Response> {
        let (host, port) = (&target.host, target.port);
        let reason = match self.internet.reaches(host, port).await {
            Ok(upstream) => return Ok(upstream),
            Err(Unreached::Names(dns_guard::ConnectError::NotPublic)) => BlockReason::NotPublic,
            Err(Unreached::BehindAProxy) => BlockReason::BehindProxy,
            Err(Unreached::Names(dns_guard::ConnectError::Failed(why))) => {
                let why = format!("couldn't reach {host}: {why}");
                return Err(text_response(StatusCode::BAD_GATEWAY, why));
            }
        };
        Err(self.record_blocked(host, port, reason).into_response())
    }
}
