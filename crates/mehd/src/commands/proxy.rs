#[cfg(test)]
mod tests;

use super::{Around, upstream::Upstream};
use crate::{
    agent_socket::bind_unix,
    gateway_client::GatewayClient,
    proxied::{self, Asked, Target, is_key, key_for},
};
use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode,
        header::{
            AUTHORIZATION, CONNECTION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HOST, LINK,
            LOCATION, PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, TE, TRAILER, TRANSFER_ENCODING,
            UPGRADE,
        },
    },
};
use base64::{
    Engine, alphabet,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use hyper::{body::Incoming, service::service_fn, upgrade::OnUpgrade};
use hyper_util::rt::TokioIo;
use meh_daemon_common::{
    http_stream::{ActivityTracker, StreamRewriter, rewrite_stream},
    service_request::ServiceRequest,
};
use meh_link::api::command_proxy::{CommandProxyRequest, FROM_THE_SERVICE};
use serde_json::json;
use std::{
    collections::BTreeSet,
    convert::Infallible,
    io,
    net::Ipv4Addr,
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream, UnixListener},
    sync::watch,
    task::JoinSet,
    time::{sleep, timeout},
};

pub const KEEPALIVE_HOST: &str = "run.meh";
const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(30);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(200);
const BASE64_DECODER: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);
const HOP_BY_HOP: [HeaderName; 5] = [
    CONNECTION,
    PROXY_AUTHORIZATION,
    TRANSFER_ENCODING,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
];

pub fn remove_hop_by_hop(headers: &mut HeaderMap) {
    let named = headers.get_all(CONNECTION).iter();
    let named = named.filter_map(|its| its.to_str().ok());
    let named = named.flat_map(|its| its.split(','));
    let named: Vec<_> = named.filter_map(|its| its.trim().parse().ok()).collect();
    let all = named.into_iter().chain(HOP_BY_HOP);
    for name in all.chain([TE, TRAILER, UPGRADE]) {
        headers.remove(name);
    }
}

pub struct ProxyConfig {
    pub request_target: CommandProxyRequest,
    pub hosts: BTreeSet<String>,
    pub gateway_client: Box<dyn Fn() -> Option<GatewayClient> + Send + Sync>,
    pub upstream_proxy: Around,
}

pub struct StartedProxy {
    pub port: u16,
    pub key: String,
}

#[derive(Clone, Copy, PartialEq)]
enum KeepaliveState {
    Waiting,
    Active,
    Closed,
}

struct CommandProxy {
    key: String,
    config: ProxyConfig,
    upstream: Upstream,
    https_rewriter: StreamRewriter,
    keepalive: watch::Sender<KeepaliveState>,
}

#[derive(Clone, PartialEq)]
enum Transport {
    TcpProxy,
    HttpTunnel(String),
    UnixSocket,
}

struct KeepaliveGuard(watch::Sender<KeepaliveState>);

impl Drop for KeepaliveGuard {
    fn drop(&mut self) {
        self.0.send_replace(KeepaliveState::Closed);
    }
}

enum ConnectAction {
    HoldKeepalive(KeepaliveGuard),
    ServeTunnel(String),
    ForwardTcp(TcpStream),
}

type PendingUpgrade = Arc<Mutex<Option<(OnUpgrade, ConnectAction)>>>;

pub async fn start(
    config: ProxyConfig,
    socket: Option<&Path>,
    on_close: impl Send + 'static,
) -> Result<StartedProxy, String> {
    let upstream = Upstream::new(&config.upstream_proxy)?;
    let socket = socket.map(bind_unix).transpose();
    let socket = socket.map_err(|why| why.to_string())?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
    let listener = listener.map_err(|why| why.to_string())?;
    let port = listener.local_addr().map_err(|why| why.to_string())?.port();
    let key = format!("{:032x}", rand::random::<u128>());
    let https_rewriter = StreamRewriter::downgrade_https_hosts(config.hosts.iter().cloned());
    let proxy = Arc::new(CommandProxy {
        key: key.clone(),
        config,
        upstream,
        https_rewriter,
        keepalive: watch::Sender::new(KeepaliveState::Waiting),
    });
    tokio::spawn(async move {
        proxy.accept_loop(listener, socket).await;
        drop(on_close);
    });
    Ok(StartedProxy { port, key })
}

fn forbidden(why: &str) -> Response<Body> {
    json_error(StatusCode::FORBIDDEN, why)
}

fn json_error(status: StatusCode, why: &str) -> Response<Body> {
    let body = json!({"detail": why, "message": why}).to_string();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let content_type = HeaderValue::from_static("application/json");
    response.headers_mut().insert(CONTENT_TYPE, content_type);
    response
}

fn proxy_auth_required() -> Response<Body> {
    let status = StatusCode::PROXY_AUTHENTICATION_REQUIRED;
    let mut response = json_error(status, "this needs the key of the command that runs");
    let header = HeaderValue::from_static("Basic realm=\"meh\"");
    response.headers_mut().insert(PROXY_AUTHENTICATE, header);
    response
}

async fn accept_unix(socket: Option<&UnixListener>) -> io::Result<tokio::net::UnixStream> {
    match socket {
        Some(socket) => Ok(socket.accept().await?.0),
        None => std::future::pending().await,
    }
}

fn is_json(headers: &HeaderMap) -> bool {
    let kind = headers.get(CONTENT_TYPE).and_then(|it| it.to_str().ok());
    let kind = kind.and_then(|it| it.split(';').next()).unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    kind == "application/json" || kind.ends_with("+json")
}

impl CommandProxy {
    async fn accept_loop(self: Arc<Self>, listener: TcpListener, socket: Option<UnixListener>) {
        let mut closed = Box::pin(self.clone().wait_for_close());
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                () = &mut closed => return,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        let _ = stream.set_nodelay(true);
                        connections.spawn(self.clone().handle_connection(TokioIo::new(stream), Transport::TcpProxy));
                    }
                    Err(_) => sleep(ACCEPT_RETRY_DELAY).await,
                },
                accepted = accept_unix(socket.as_ref()) => match accepted {
                    Ok(stream) => {
                        connections.spawn(self.clone().handle_connection(TokioIo::new(stream), Transport::UnixSocket));
                    }
                    Err(_) => sleep(ACCEPT_RETRY_DELAY).await,
                },
                Some(_) = connections.join_next() => {}
            }
        }
    }

    async fn wait_for_close(self: Arc<Self>) {
        let mut keepalive = self.keepalive.subscribe();
        let started = keepalive.wait_for(|state| *state != KeepaliveState::Waiting);
        if timeout(KEEPALIVE_TIMEOUT, started).await.is_ok() {
            let _ = keepalive
                .wait_for(|state| *state == KeepaliveState::Closed)
                .await;
        }
    }

    fn handle_connection<Io>(
        self: Arc<Self>,
        io: Io,
        transport: Transport,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>>
    where
        Io: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    {
        Box::pin(async move {
            let pending = PendingUpgrade::default();
            let service = service_fn(|request| {
                let (proxy, transport, pending) =
                    (self.clone(), transport.clone(), pending.clone());
                async move {
                    Ok::<_, Infallible>(proxy.handle_request(transport, &pending, request).await)
                }
            });
            let served = proxied::server().serve_connection(io, service);
            if served.with_upgrades().await.is_err() {
                return;
            }
            let Some((upgrade, action)) = pending.lock().unwrap().take() else {
                return;
            };
            let Ok(tunnel) = upgrade.await else {
                return;
            };
            let mut tunnel = TokioIo::new(tunnel);
            match action {
                ConnectAction::HoldKeepalive(_guard) => {
                    let mut buf = [0; 64];
                    while tunnel.read(&mut buf).await.is_ok_and(|read| read > 0) {}
                }
                ConnectAction::ServeTunnel(host) => {
                    self.handle_connection(tunnel.into_inner(), Transport::HttpTunnel(host))
                        .await;
                }
                ConnectAction::ForwardTcp(mut upstream) => {
                    let _ = tokio::io::copy_bidirectional(&mut tunnel, &mut upstream).await;
                }
            }
        })
    }

    async fn handle_request(
        &self,
        transport: Transport,
        pending: &PendingUpgrade,
        mut request: Request<Incoming>,
    ) -> Response<Body> {
        if transport == Transport::TcpProxy {
            match request.headers().get(PROXY_AUTHORIZATION) {
                None => return proxy_auth_required(),
                Some(key) if is_key(key.as_bytes(), &key_for(&self.key)) => {}
                Some(_) => return forbidden("that command isn't running anymore"),
            }
        }
        let asked = match &transport {
            Transport::TcpProxy => Asked::OfAProxy,
            Transport::HttpTunnel(host) => Asked::Within(host),
            Transport::UnixSocket => Asked::OverASocket,
        };
        let target = match Target::of(&request, asked) {
            Ok(target) => target,
            Err(why) => return json_error(StatusCode::BAD_REQUEST, why),
        };
        if request.method() == Method::CONNECT {
            return match self.handle_connect(target).await {
                Ok(action) => {
                    let upgrade = hyper::upgrade::on(&mut request);
                    *pending.lock().unwrap() = Some((upgrade, action));
                    Response::default()
                }
                Err(response) => response,
            };
        }
        let host = &target.host;
        let is_extension_host = self.config.hosts.contains(host);
        if transport == Transport::UnixSocket {
            return match is_extension_host {
                true => self.handle_socket_service_request(&target, request).await,
                false => {
                    let host_header = request.headers()[HOST].to_str().unwrap_or_default();
                    let path = request.uri().path_and_query();
                    let path = path.map_or("/", |path| path.as_str());
                    let url = format!("https://{host_header}{path}");
                    self.forward_upstream(host, &url, request).await
                }
            };
        }
        match is_extension_host {
            true if !target.is_encrypted && target.port == 80 => {
                self.forward_http_to_gateway(host, request).await
            }
            true => forbidden(&format!("{host} is only behind this at http://{host}")),
            false => {
                let url = request.uri().to_string();
                self.forward_upstream(host, &url, request).await
            }
        }
    }

    async fn handle_socket_service_request(
        &self,
        target: &Target,
        request: Request<Incoming>,
    ) -> Response<Body> {
        let mut auth_headers = request.headers().get_all(AUTHORIZATION).iter();
        if !auth_headers.any(|value| self.contains_key(value)) {
            return forbidden("this needs the key of the command that runs");
        }
        let host = &target.host;
        match target.port {
            443 => self.forward_to_gateway(host, request).await,
            _ => forbidden(&format!("{host} is only behind this at its usual port")),
        }
    }

    async fn handle_connect(&self, target: Target) -> Result<ConnectAction, Response<Body>> {
        let Target { host, port, .. } = target;
        if host == KEEPALIVE_HOST {
            let is_first = self.keepalive.send_if_modified(|state| {
                let is_first = *state == KeepaliveState::Waiting;
                if is_first {
                    *state = KeepaliveState::Active;
                }
                is_first
            });
            return is_first
                .then(|| ConnectAction::HoldKeepalive(KeepaliveGuard(self.keepalive.clone())))
                .ok_or_else(|| forbidden("that command runs already"));
        }
        match self.config.hosts.contains(&host) {
            true if port == 80 => Ok(ConnectAction::ServeTunnel(host)),
            true => Err(forbidden(&format!(
                "{host} is only behind this at http://{host}"
            ))),
            false => {
                let stream = self.upstream.connect_tcp(&host, port).await;
                stream.map(ConnectAction::ForwardTcp).map_err(|why| {
                    let why = format!("couldn't reach {host}: {why}");
                    json_error(StatusCode::BAD_GATEWAY, &why)
                })
            }
        }
    }

    fn downgrade_link_and_location_headers(&self, headers: &mut HeaderMap) {
        for (name, value) in headers {
            if [LINK, LOCATION].contains(name)
                && let Ok(rewritten) = self.https_rewriter.rewrite_all(value.as_bytes()).try_into()
            {
                *value = rewritten;
            }
        }
    }

    async fn forward_http_to_gateway(
        &self,
        host: &str,
        request: Request<Incoming>,
    ) -> Response<Body> {
        let is_head = request.method() == Method::HEAD;
        let response = self.forward_to_gateway(host, request).await;
        let (mut parts, body) = response.into_parts();
        self.downgrade_link_and_location_headers(&mut parts.headers);
        let is_readable = is_json(&parts.headers) && !parts.headers.contains_key(CONTENT_ENCODING);
        if is_head || !is_readable {
            return Response::from_parts(parts, body);
        }
        parts.headers.remove(CONTENT_LENGTH);
        let body = rewrite_stream(
            body.into_data_stream(),
            self.https_rewriter.clone(),
            ActivityTracker::new(),
        );
        Response::from_parts(parts, body)
    }

    async fn forward_to_gateway(&self, host: &str, request: Request<Incoming>) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
        let Some(gateway_client) = (self.config.gateway_client)() else {
            let why = "this device isn't connected to the gateway";
            return json_error(StatusCode::BAD_GATEWAY, why);
        };
        let request = ServiceRequest {
            target: CommandProxyRequest {
                url: format!("https://{host}{path}"),
                ..self.config.request_target.clone()
            },
            method: parts.method,
            headers: self.strip_key_and_hop_headers(parts.headers),
            body: Body::new(body),
        };
        let response = gateway_client.send_to_service(request).await;
        let (mut parts, body) = response.into_parts();
        remove_hop_by_hop(&mut parts.headers);
        if parts.headers.remove(FROM_THE_SERVICE).is_none() {
            const MAX_ERROR_BYTES: usize = 64 * 1024;
            let mut body = body;
            let mut buf = Vec::new();
            while buf.len() < MAX_ERROR_BYTES {
                let frame = std::future::poll_fn(|cx| {
                    hyper::body::Body::poll_frame(Pin::new(&mut body), cx)
                })
                .await;
                let Some(Ok(frame)) = frame else {
                    break;
                };
                if let Ok(data) = frame.into_data() {
                    let take = (MAX_ERROR_BYTES - buf.len()).min(data.len());
                    buf.extend_from_slice(&data[..take]);
                }
            }
            let why = String::from_utf8_lossy(&buf).trim().to_owned();
            return json_error(parts.status, &why);
        }
        Response::from_parts(parts, body)
    }

    async fn forward_upstream(
        &self,
        host: &str,
        url: &str,
        request: Request<Incoming>,
    ) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let failed = |why: &str| {
            let why = format!("couldn't reach {host}: {why}");
            json_error(StatusCode::BAD_GATEWAY, &why)
        };
        let Ok(url) = url.parse() else {
            return failed("that isn't a valid URL");
        };
        let mut upstream_request = reqwest::Request::new(parts.method, url);
        *upstream_request.headers_mut() = self.strip_key_and_hop_headers(parts.headers);
        upstream_request.headers_mut().remove(HOST);
        let has_body = !hyper::body::Body::is_end_stream(&body);
        if has_body {
            let body = Body::new(body).into_data_stream();
            *upstream_request.body_mut() = Some(reqwest::Body::wrap_stream(body));
        }
        match self.upstream.send_http(upstream_request).await {
            Ok(upstream_response) => {
                let (status, mut headers) = (
                    upstream_response.status(),
                    upstream_response.headers().clone(),
                );
                remove_hop_by_hop(&mut headers);
                let mut response =
                    Response::new(Body::from_stream(upstream_response.bytes_stream()));
                (*response.status_mut(), *response.headers_mut()) = (status, headers);
                response
            }
            Err(why) => failed(&why),
        }
    }

    fn contains_key(&self, value: &HeaderValue) -> bool {
        let matches_key = |text: &[u8]| {
            let mut windows = text.windows(self.key.len());
            windows.any(|window| is_key(window, &self.key))
        };
        let words = value.as_bytes().split(u8::is_ascii_whitespace);
        let mut decoded = words.filter_map(|word| BASE64_DECODER.decode(word).ok());
        matches_key(value.as_bytes()) || decoded.any(|text| matches_key(&text))
    }

    fn strip_key_and_hop_headers(&self, mut headers: HeaderMap) -> HeaderMap {
        let matching = headers.iter().filter(|(_, value)| self.contains_key(value));
        let mut to_remove: Vec<_> = matching.map(|(name, _)| name.clone()).collect();
        to_remove.extend(HOP_BY_HOP);
        to_remove.iter().for_each(|name| drop(headers.remove(name)));
        headers
    }
}

pub fn connect_keepalive(port: u16, key: &str) -> io::Result<std::net::TcpStream> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    let key = key_for(key);
    let request = format!(
        "CONNECT {KEEPALIVE_HOST}:80 HTTP/1.1\r\nHost: {KEEPALIVE_HOST}\r\n{PROXY_AUTHORIZATION}: {key}\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    let mut lines = BufReader::with_capacity(1, stream.try_clone()?).lines();
    let status = lines.next().transpose()?.unwrap_or_default();
    if status.split(' ').nth(1) != Some("200") {
        return Err(io::Error::other("the way to it is closed again"));
    }
    while lines
        .next()
        .transpose()?
        .is_some_and(|line| !line.is_empty())
    {}
    Ok(stream)
}
