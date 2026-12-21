mod decisions;
mod git;
mod keys;
mod models;
mod telling;
#[cfg(test)]
mod tests;
mod tunnel;

use crate::{
    adapter::Reply,
    commands::door::key_for,
    harness::model_service::{GetsToItsModels, ModelService},
    internet::{Internet, Unreached},
    passage::Errand,
    way::{Way, said},
};
use aws_lc_rs::constant_time::verify_slices_are_equal;
use axum::{
    body::Body,
    http::{
        HeaderValue, Method, Request, StatusCode,
        header::{
            CONTENT_LENGTH, HOST, PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, TRANSFER_ENCODING,
        },
        uri::Authority,
    },
    response::Response,
};
use decisions::{GITHUB, Wants};
pub use decisions::{Refused, Why};
use hyper::{body::Incoming, server::conn::http1, service::service_fn, upgrade::OnUpgrade};
use hyper_util::rt::{TokioIo, TokioTimer};
pub use keys::Keys;
use meh_link::sites::Sites;
use meh_proto::id::{ProfileId, ThreadId};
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

const MOST_AT_ONCE: usize = 128;
const FULL: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";
const LONGEST_HEAD: usize = 64 * 1024;
const SAYS_WHAT_IT_WANTS_WITHIN: Duration = Duration::from_secs(2 * 60);
const QUIET_FOR: Duration = Duration::from_secs(15 * 60);
const AFTER_A_FAILED_ACCEPT: Duration = Duration::from_millis(200);
const OVER_HTTP: u16 = 80;
const ENCRYPTED: u16 = 443;

pub trait Keeper: Send + Sync {
    fn sites(&self) -> Sites;
    fn way(&self) -> Option<Way> {
        None
    }
    fn branch(&self, room: ThreadId) -> Option<String>;
    fn model_key(&self, room: ThreadId, profile: ProfileId) -> Reply<'_, String>;
    fn refused(&self, room: ThreadId, refused: Refused);
    fn pushed(&self, room: ThreadId);

    fn carries(&self, errand: Errand) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(async move {
            match self.way() {
                Some(way) => way.carry(errand).await,
                None => {
                    let why = "this device isn't connected to the gateway";
                    said(StatusCode::BAD_GATEWAY, why)
                }
            }
        })
    }
}

pub struct Lodger {
    pub port: Option<u16>,
    pub thread: ThreadId,
    pub profile: ProfileId,
    pub repository: String,
    pub models: GetsToItsModels,
}

pub enum Listens {
    OnASocket(UnixListener),
    OnAPort(TcpListener),
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

impl Listens {
    fn poll_accept(&self, context: &mut Context<'_>) -> Poll<io::Result<Box<dyn Stream>>> {
        match self {
            Self::OnASocket(listener) => {
                let accepted = ready!(listener.poll_accept(context));
                Poll::Ready(accepted.map(|(stream, _)| Box::new(stream) as _))
            }
            Self::OnAPort(listener) => {
                let (stream, _) = ready!(listener.poll_accept(context))?;
                let _ = stream.set_nodelay(true);
                Poll::Ready(Ok(Box::new(stream)))
            }
        }
    }
}

struct Entrance(Mutex<Option<Listens>>);

impl Entrance {
    async fn accept(&self) -> io::Result<Box<dyn Stream>> {
        poll_fn(|context| match &*self.0.lock().unwrap() {
            Some(listens) => listens.poll_accept(context),
            None => Poll::Pending,
        })
        .await
    }

    fn closes(&self) {
        self.0.lock().unwrap().take();
    }
}

pub struct RoomDoor {
    inside: Arc<Inside>,
    entrance: Arc<Entrance>,
    serving: AbortHandle,
}

impl Drop for RoomDoor {
    fn drop(&mut self) {
        self.serving.abort();
        self.entrance.closes();
    }
}

struct Inside {
    lodger: Lodger,
    keeper: Arc<dyn Keeper>,
    internet: Internet,
    secret: Option<String>,
    placeholder: String,
    refused: Mutex<HashSet<Refused>>,
}

enum After {
    Answers(String),
    Tunnels { to: Target, there: TcpStream },
    Joins(Box<dyn Stream>),
}

type Next = Mutex<Option<(OnUpgrade, After)>>;

#[derive(Debug)]
struct Target {
    host: String,
    port: u16,
}

enum Handler {
    Git,
    Models(&'static ModelService),
}

fn is_it(one: &[u8], other: &str) -> bool {
    verify_slices_are_equal(one, other.as_bytes()).is_ok()
}

const NOT_A_PROXY_REQUEST: &str = "this is a proxy, and that names no host";
const TWO_HOSTS: &str = "that names two hosts";
const ODD: &str = "meh can't tell what that asks for";

fn read(authority: &Authority, usual: Option<u16>) -> Result<Target, &'static str> {
    let (host, port) = (authority.host(), authority.port_u16());
    let is_only_a_host = authority.as_str() == host;
    let port = port.or(usual.filter(|_| is_only_a_host)).ok_or(ODD)?;
    if authority.as_str().contains('@') {
        return Err(ODD);
    }
    let host = host.to_ascii_lowercase();
    Ok(Target { host, port })
}

impl Target {
    fn of<B>(request: &Request<B>, within: Option<&str>) -> Result<Self, &'static str> {
        let (uri, headers) = (request.uri(), request.headers());
        let is_connect = request.method() == Method::CONNECT;
        if is_connect && within.is_some() || uri.scheme_str().is_some_and(|it| it != "http") {
            return Err(ODD);
        }
        let usual = (!is_connect).then_some(OVER_HTTP);
        let named = uri
            .authority()
            .map(|named| read(named, usual))
            .transpose()?;
        let within = within.map(|host| Self {
            host: host.to_owned(),
            port: OVER_HTTP,
        });
        let to = match (named, within) {
            (Some(named), Some(within)) if !named.is(&within) => return Err(TWO_HOSTS),
            (Some(to), _) | (None, Some(to)) => to,
            (None, None) => return Err(NOT_A_PROXY_REQUEST),
        };
        let has_a_body = headers.contains_key(TRANSFER_ENCODING)
            || headers.get_all(CONTENT_LENGTH).iter().any(|it| it != "0");
        if is_connect && has_a_body {
            return Err(ODD);
        }
        let mut hosts = headers.get_all(HOST).iter();
        let said = hosts.next().map(|it| {
            let it = it.to_str().ok().and_then(|it| it.parse().ok());
            read(&it.ok_or(ODD)?, Some(to.port))
        });
        match (said.transpose()?, hosts.next()) {
            (None, None) => Ok(to),
            (Some(said), None) if said.is(&to) => Ok(to),
            _ => Err(TWO_HOSTS),
        }
    }

    fn is(&self, other: &Self) -> bool {
        self.host == other.host && self.port == other.port
    }
}

impl RoomDoor {
    pub fn open(
        listens: Listens,
        lodger: Lodger,
        keys: Keys,
        keeper: Arc<dyn Keeper>,
        internet: Internet,
    ) -> Self {
        let secret = match listens {
            Listens::OnASocket(_) => None,
            Listens::OnAPort(_) => Some(keys.secret),
        };
        let inside = Arc::new(Inside {
            lodger,
            keeper,
            internet,
            secret,
            placeholder: keys.placeholder,
            refused: Mutex::default(),
        });
        let entrance = Arc::new(Entrance(Mutex::new(Some(listens))));
        let serving = tokio::spawn(inside.clone().lets_out(entrance.clone()));
        Self {
            inside,
            entrance,
            serving: serving.abort_handle(),
        }
    }

    pub fn lodger(&self) -> &Lodger {
        &self.inside.lodger
    }

    pub fn placeholder(&self) -> &str {
        &self.inside.placeholder
    }
}

fn wants_the_secret() -> Response {
    let status = StatusCode::PROXY_AUTHENTICATION_REQUIRED;
    let mut answer = said(status, "this needs the secret of the sandbox it's for");
    let how = HeaderValue::from_static("Basic realm=\"meh\"");
    answer.headers_mut().insert(PROXY_AUTHENTICATE, how);
    answer
}

impl Inside {
    async fn lets_out(self: Arc<Self>, entrance: Arc<Entrance>) {
        let (mut all, space) = (JoinSet::new(), Arc::new(Semaphore::new(MOST_AT_ONCE)));
        loop {
            tokio::select! {
                accepted = entrance.accept() => match (accepted, space.clone().try_acquire_owned()) {
                    (Ok(stream), Ok(place)) => {
                        let served = self.clone().serves(stream, None);
                        all.spawn(async move {
                            served.await;
                            drop(place);
                        });
                    }
                    (Ok(mut stream), Err(_)) => drop(stream.write_all(FULL).await),
                    (Err(_), _) => sleep(AFTER_A_FAILED_ACCEPT).await,
                },
                Some(_) = all.join_next() => {}
            }
        }
    }

    fn serves(
        self: Arc<Self>,
        stream: Box<dyn Stream>,
        within: Option<String>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async move {
            let next = Arc::new(Next::default());
            let answers = service_fn(|request| {
                let (inside, within, next) = (self.clone(), within.clone(), next.clone());
                async move {
                    let answer = inside.answers(within.as_deref(), &next, request).await;
                    Ok::<_, Infallible>(answer)
                }
            });
            let served = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(SAYS_WHAT_IT_WANTS_WITHIN)
                .max_buf_size(LONGEST_HEAD)
                .serve_connection(TokioIo::new(stream), answers);
            if served.with_upgrades().await.is_err() {
                return;
            }
            let Some((upgrades, after)) = next.lock().unwrap().take() else {
                return;
            };
            let Ok(here) = upgrades.await else {
                return;
            };
            let here: Box<dyn Stream> = Box::new(TokioIo::new(here));
            match after {
                After::Answers(host) => self.serves(here, Some(host)).await,
                After::Tunnels { to, there } => {
                    if let Err(why) = tunnel::passes(here, there, &to.host).await {
                        self.refuses(&to.host, to.port, why);
                    }
                }
                After::Joins(there) => tunnel::joins(here, there).await,
            }
        })
    }

    fn may_ask(&self, request: &Request<Incoming>) -> bool {
        let Some(secret) = &self.secret else {
            return true;
        };
        let said = request.headers().get(PROXY_AUTHORIZATION);
        said.is_some_and(|said| is_it(said.as_bytes(), &key_for(secret)))
    }

    async fn answers(
        &self,
        within: Option<&str>,
        next: &Next,
        mut request: Request<Incoming>,
    ) -> Response {
        if within.is_none() && !self.may_ask(&request) {
            return wants_the_secret();
        }
        let to = match Target::of(&request, within) {
            Ok(to) => to,
            Err(why) => return said(StatusCode::BAD_REQUEST, why),
        };
        let handler = self.handles(&to);
        if request.method() == Method::CONNECT {
            let after = match handler {
                Some(_) => Ok(After::Answers(to.host)),
                None => self.reaches(to).await,
            };
            return match after {
                Ok(after) => {
                    let upgrades = hyper::upgrade::on(&mut request);
                    *next.lock().unwrap() = Some((upgrades, after));
                    Response::default()
                }
                Err(refused) => refused,
            };
        }
        match handler {
            Some(Handler::Git) => self.git(request.map(Body::new)).await,
            Some(Handler::Models(service)) => self.asks_a_model(service, next, request).await,
            None => self.refuses_unencrypted(&to.host, to.port).answer(),
        }
    }

    fn handles(&self, to: &Target) -> Option<Handler> {
        let models = match &self.lodger.models {
            GetsToItsModels::ThroughMeh { service, .. } => Some(*service),
            GetsToItsModels::Itself(_) => None,
        };
        match &*to.host {
            _ if to.port != OVER_HTTP => None,
            GITHUB => Some(Handler::Git),
            host => models
                .filter(|service| service.host == host)
                .map(Handler::Models),
        }
    }

    async fn reaches(&self, to: Target) -> Result<After, Response> {
        let (host, port) = (&to.host, to.port);
        let decided = self.decides(host, port, &Wants::Tunnel);
        decided.map_err(|refused| refused.answer())?;
        let why = match self.internet.reaches(host, port).await {
            Ok(there) => return Ok(After::Tunnels { to, there }),
            Err(Unreached::NotPublic) => Why::NotPublic,
            Err(Unreached::BehindAProxy) => Why::CantBeChecked,
            Err(Unreached::Failed(why)) => {
                let why = format!("couldn't reach {host}: {why}");
                return Err(said(StatusCode::BAD_GATEWAY, why));
            }
        };
        Err(self.refuses(host, port, why).answer())
    }
}
