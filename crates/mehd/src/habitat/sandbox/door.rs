mod decisions;
mod git;
mod keys;
mod models;
mod passing;
mod telling;
#[cfg(test)]
mod tests;
mod tunnel;

use crate::{
    adapter::Reply,
    gateway_client::GatewayClient,
    git_request::GitRequest,
    harness::model_service::{GetsToItsModels, ModelService},
    http_response::text_response,
    internet::{Internet, Unreached},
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
use decisions::GITHUB;
pub use decisions::{Refused, Why};
use hyper::{body::Incoming, service::service_fn, upgrade::OnUpgrade};
use hyper_util::rt::TokioIo;
pub use keys::Keys;
use meh_link::names;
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
const QUIET_FOR: Duration = Duration::from_secs(15 * 60);
const AFTER_A_FAILED_ACCEPT: Duration = Duration::from_millis(200);
const OVER_HTTP: u16 = 80;

pub trait Keeper: Send + Sync {
    fn gateway_client(&self) -> Option<GatewayClient> {
        None
    }
    fn branch(&self, room: ThreadId) -> Option<String>;
    fn model_key(&self, room: ThreadId, profile: ProfileId) -> Reply<'_, String>;
    fn refused(&self, room: ThreadId, refused: Refused);
    fn pushed(&self, room: ThreadId);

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
    Joins(Box<dyn Stream>),
}

type Next = Mutex<Option<(OnUpgrade, After)>>;

enum Handler<'a> {
    Git,
    Models(&'a ModelService),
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
    let mut answer = text_response(status, "this needs the secret of the sandbox it's for");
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
            let served = proxied::server().serve_connection(TokioIo::new(stream), answers);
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
                After::Joins(there) => tunnel::joins(here, there).await,
            }
        })
    }

    fn may_ask(&self, request: &Request<Incoming>) -> bool {
        let Some(secret) = &self.secret else {
            return true;
        };
        let said = request.headers().get(PROXY_AUTHORIZATION);
        said.is_some_and(|said| is_key(said.as_bytes(), &key_for(secret)))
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
        let asked = within.map_or(Asked::OfAProxy, Asked::Within);
        let to = match Target::of(&request, asked) {
            Ok(to) if to.is_encrypted => return text_response(StatusCode::BAD_REQUEST, ODD),
            Ok(to) => to,
            Err(why) => return text_response(StatusCode::BAD_REQUEST, why),
        };
        let handler = self.handles(&to);
        if request.method() == Method::CONNECT {
            let after = match handler {
                Some(_) => Ok(After::Answers(to.host)),
                None => self
                    .reaches(&to)
                    .await
                    .map(|there| After::Joins(Box::new(there))),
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
            None => self.passes_on(&to, request).await,
        }
    }

    fn handles(&self, to: &Target) -> Option<Handler<'_>> {
        let models = match &self.lodger.models {
            GetsToItsModels::ThroughMeh { service, .. } => Some(service),
            GetsToItsModels::Itself { .. } => None,
        };
        match &*to.host {
            _ if to.port != OVER_HTTP => None,
            GITHUB => Some(Handler::Git),
            host => models
                .filter(|service| service.host == host)
                .map(Handler::Models),
        }
    }

    async fn reaches(&self, to: &Target) -> Result<TcpStream, Response> {
        let (host, port) = (&to.host, to.port);
        let why = match self.internet.reaches(host, port).await {
            Ok(there) => return Ok(there),
            Err(Unreached::Names(names::Unreached::NotPublic)) => Why::NotPublic,
            Err(Unreached::BehindAProxy) => Why::CantBeChecked,
            Err(Unreached::Names(names::Unreached::Failed(why))) => {
                let why = format!("couldn't reach {host}: {why}");
                return Err(text_response(StatusCode::BAD_GATEWAY, why));
            }
        };
        Err(self.refuses(host, port, why).answer())
    }
}
