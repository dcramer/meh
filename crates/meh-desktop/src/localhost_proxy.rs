mod access;
mod headers;

#[cfg(test)]
mod tests;

use access::{Access, Entry};
use axum::{
    body::Body,
    http::{
        HeaderValue, Request, Response, StatusCode, Uri,
        header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName, LOCATION, REFERRER_POLICY, SET_COOKIE},
    },
};
use headers::Rewrite;
use hyper::{
    body::Incoming,
    client::conn::http1 as client,
    server::conn::http1 as server,
    service::service_fn,
    upgrade::{self, OnUpgrade},
};
use hyper_util::rt::{TokioIo, TokioTimer};
use meh_client::local_host::LocalHost;
use meh_link::tunnel::{Tunnel, copy_both_ways};
use meh_proto::id::DeviceId;
use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, Ipv6Addr},
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::{AbortHandle, JoinSet},
    time::timeout,
};

const MOST_LISTENERS: usize = 16;
const MOST_CONNECTIONS: usize = 128;
const BIND_ATTEMPTS: usize = 10;
const IDLE_LISTENER: Duration = Duration::from_secs(60 * 60);
const IDLE_CONNECTION: Duration = Duration::from_secs(60);
const PROBE_TIMEOUT: Duration = Duration::from_millis(200);

pub type Connecting = Pin<Box<dyn Future<Output = Result<Tunnel, String>> + Send>>;
pub type Connect = Arc<dyn Fn() -> Connecting + Send + Sync>;

pub struct RemotePort {
    pub device: DeviceId,
    pub port: u16,
    pub host: LocalHost,
    pub connect: Connect,
}

#[derive(Clone, Default)]
pub struct LocalhostProxies(Arc<tokio::sync::Mutex<Vec<Listener>>>);

struct Listener {
    device: DeviceId,
    remote_port: u16,
    proxy: Arc<Proxy>,
    task: AbortHandle,
}

struct Proxy {
    port: u16,
    remote: Mutex<Remote>,
    access: Access,
}

#[derive(Clone)]
struct Remote {
    connect: Connect,
    rewrite: Rewrite,
}

struct Loopback {
    v4: TcpListener,
    v6: Option<TcpListener>,
    port: u16,
}

#[derive(Default)]
struct Connection {
    upstream: Option<client::SendRequest<Incoming>>,
    drivers: JoinSet<()>,
    upgraded: Option<(OnUpgrade, OnUpgrade)>,
}

impl LocalhostProxies {
    pub async fn open(&self, remote: RemotePort, url: &str) -> io::Result<String> {
        let mut listeners = self.0.lock().await;
        listeners.retain(|its| !its.task.is_finished());
        let same = |its: &Listener| (its.device, its.remote_port) == (remote.device, remote.port);
        if let Some(its) = listeners.iter().find(|its| same(its)) {
            its.proxy.set_remote(&remote);
            return Ok(its.proxy.entry_url(url));
        }
        let loopback = Loopback::bind(remote.port).await?;
        let proxy = Arc::new(Proxy {
            port: loopback.port,
            remote: Mutex::new(Remote::of(&remote, loopback.port)),
            access: Access::new(loopback.port),
        });
        if listeners.len() >= MOST_LISTENERS {
            listeners.remove(0);
        }
        let task = tokio::spawn(proxy.clone().listen(loopback)).abort_handle();
        let entry = proxy.entry_url(url);
        listeners.push(Listener {
            device: remote.device,
            remote_port: remote.port,
            proxy,
            task,
        });
        Ok(entry)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Remote {
    fn of(remote: &RemotePort, port: u16) -> Self {
        Self {
            connect: remote.connect.clone(),
            rewrite: Rewrite::new(&remote.host, port, remote.port),
        }
    }
}

impl Loopback {
    async fn bind(preferred: u16) -> io::Result<Self> {
        if !is_answered(preferred).await
            && let Ok(both) = Self::at(preferred).await
        {
            return Ok(both);
        }
        let mut last = Self::at(0).await;
        for _ in 1..BIND_ATTEMPTS {
            if last.is_ok() {
                break;
            }
            last = Self::at(0).await;
        }
        last
    }

    async fn at(port: u16) -> io::Result<Self> {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let port = v4.local_addr()?.port();
        let v6 = match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
            Ok(v6) => Some(v6),
            Err(error) if is_taken(&error) => return Err(error),
            Err(_) => None,
        };
        Ok(Self { v4, v6, port })
    }

    async fn accept(&self) -> io::Result<TcpStream> {
        let accepted = match &self.v6 {
            Some(v6) => tokio::select! {
                accepted = self.v4.accept() => accepted,
                accepted = v6.accept() => accepted,
            },
            None => self.v4.accept().await,
        };
        accepted.map(|(stream, _)| stream)
    }
}

fn is_taken(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
    )
}

async fn is_answered(port: u16) -> bool {
    let answers = async |address: std::net::IpAddr| {
        matches!(
            timeout(PROBE_TIMEOUT, TcpStream::connect((address, port))).await,
            Ok(Ok(_))
        )
    };
    answers(Ipv4Addr::LOCALHOST.into()).await || answers(Ipv6Addr::LOCALHOST.into()).await
}

impl Proxy {
    fn remote(&self) -> Remote {
        let remote = self.remote.lock().unwrap_or_else(PoisonError::into_inner);
        remote.clone()
    }

    fn set_remote(&self, to: &RemotePort) {
        *self.remote.lock().unwrap_or_else(PoisonError::into_inner) = Remote::of(to, self.port);
    }

    fn entry_url(&self, url: &str) -> String {
        let rewrite = self.remote().rewrite;
        let ticket = self.access.issue(rewrite.own_url(url));
        format!("{}{}{ticket}", rewrite.own_origin(), access::ENTRY_PATH)
    }

    async fn listen(self: Arc<Self>, loopback: Loopback) {
        let free = Arc::new(Semaphore::new(MOST_CONNECTIONS));
        let mut connections = JoinSet::new();
        loop {
            while connections.try_join_next().is_some() {}
            let Ok(permit) = free.clone().acquire_owned().await else {
                return;
            };
            match timeout(IDLE_LISTENER, loopback.accept()).await {
                Ok(Ok(stream)) => {
                    let proxy = self.clone();
                    connections.spawn(async move {
                        let _permit = permit;
                        proxy.serve(stream).await;
                    });
                }
                Ok(Err(error)) => {
                    tracing::warn!("exception.message" = %error, "a local page's listener couldn't accept");
                    tokio::time::sleep(PROBE_TIMEOUT).await;
                }
                Err(_) => {
                    drop(permit);
                    if free.available_permits() == MOST_CONNECTIONS {
                        return;
                    }
                }
            }
        }
    }

    async fn serve(&self, stream: TcpStream) {
        let _ = stream.set_nodelay(true);
        let connection = tokio::sync::Mutex::new(Connection::default());
        let answers = service_fn(|request| async {
            let mut connection = connection.lock().await;
            Ok::<_, Infallible>(self.answer(request, &mut connection).await)
        });
        let _ = server::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(IDLE_CONNECTION)
            .serve_connection(TokioIo::new(stream), answers)
            .with_upgrades()
            .await;
        let mut connection = connection.into_inner();
        if let Some((browser, server)) = connection.upgraded.take()
            && let Ok((browser, server)) = tokio::try_join!(browser, server)
        {
            let _ = copy_both_ways(TokioIo::new(browser), TokioIo::new(server)).await;
        }
    }

    async fn answer(
        &self,
        request: Request<Incoming>,
        connection: &mut Connection,
    ) -> Response<Body> {
        let remote = self.remote();
        match self.access.check(&request, &remote.rewrite) {
            Entry::Allowed => {}
            Entry::Starts { url, cookie } => return enters(&url, &cookie),
            Entry::Refused => return says(StatusCode::FORBIDDEN, "Open this page from meh."),
        }
        match connection.forward(request, &remote).await {
            Ok(response) => response,
            Err(why) => says(
                StatusCode::BAD_GATEWAY,
                &format!("Couldn't load this page: {why}."),
            ),
        }
    }
}

impl Connection {
    async fn forward(
        &mut self,
        mut request: Request<Incoming>,
        remote: &Remote,
    ) -> Result<Response<Body>, String> {
        let browser = upgrade::on(&mut request);
        let target = request.uri().path_and_query();
        let target = target.map_or("/", |target| target.as_str());
        *request.uri_mut() = Uri::try_from(target).map_err(|error| error.to_string())?;
        remote.rewrite.request(request.headers_mut());
        let mut response = self.send(request, &remote.connect).await?;
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            self.upgraded = Some((browser, upgrade::on(&mut response)));
        }
        remote.rewrite.response(response.headers_mut());
        Ok(response.map(Body::new))
    }

    async fn send(
        &mut self,
        mut request: Request<Incoming>,
        connect: &Connect,
    ) -> Result<Response<Incoming>, String> {
        if let Some(mut open) = self.upstream.take()
            && open.ready().await.is_ok()
        {
            match open.try_send_request(request).await {
                Ok(response) => {
                    self.upstream = Some(open);
                    return Ok(response);
                }
                Err(mut failed) => match failed.take_message() {
                    Some(unsent) => request = unsent,
                    None => return Err(failed.into_error().to_string()),
                },
            }
        }
        let tunnel = connect().await?;
        let (mut open, driver) = client::handshake(TokioIo::new(tunnel))
            .await
            .map_err(|error| error.to_string())?;
        while self.drivers.try_join_next().is_some() {}
        self.drivers.spawn(async move {
            let _ = driver.with_upgrades().await;
        });
        let response = open.send_request(request).await;
        self.upstream = Some(open);
        response.map_err(|error| error.to_string())
    }
}

fn with(mut response: Response<Body>, name: HeaderName, value: &str) -> Response<Body> {
    if let Ok(value) = HeaderValue::from_str(value) {
        response.headers_mut().insert(name, value);
    }
    response
}

fn enters(url: &str, cookie: &str) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::SEE_OTHER;
    let response = with(response, LOCATION, url);
    let response = with(response, SET_COOKIE, cookie);
    let response = with(response, REFERRER_POLICY, "no-referrer");
    with(response, CACHE_CONTROL, "no-store")
}

fn says(status: StatusCode, text: &str) -> Response<Body> {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>meh</title>\
         <body style=\"font:15px/1.6 system-ui;padding:32px;color:#5e5c57\">{text}"
    );
    let mut response = Response::new(Body::from(page));
    *response.status_mut() = status;
    let response = with(response, CONTENT_TYPE, "text/html; charset=utf-8");
    with(response, CACHE_CONTROL, "no-store")
}
