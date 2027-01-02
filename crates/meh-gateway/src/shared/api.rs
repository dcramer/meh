mod concurrency_limits;
mod live;
mod relay;
#[cfg(test)]
mod tests;
mod unread;

use concurrency_limits::Place;
pub use concurrency_limits::{Places, Room, if_theres_room};
#[cfg(test)]
pub use live::listens;
pub use live::{AsItComes, Goes, Listener, Sent, Software, event, once, stream};
pub use relay::ToThread;
pub use relay::{
    DeviceRelay, LINKS_AGAIN_WITHIN, Reached, Relay, ThreadRelay, Words, agent_is_on, asks,
    asks_about, comes_back, isnt_expired, may_go_on, relayed, tells, where_it_runs, words,
};
pub use unread::hears_the_answer_while_sending;

use crate::{
    Gateway, GatewayError, Result,
    shared::access::{Authenticated, Caller, WorkerCaller},
};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{
        ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, RawPathParams, Request, State,
    },
    http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{MethodFilter, on},
};
use meh_link::{
    api::{
        Endpoint, Hidden, Scope,
        endpoint::{self, Duplex, File, Means},
        error::{Detailed, PROBLEM},
        files::UNKNOWN_KIND,
    },
    listen::UnauthSlot,
};
use std::{any::TypeId, io, net::IpAddr, sync::Arc};
use tokio::{
    sync::watch,
    task::{AbortHandle, JoinHandle},
};
use tracing::{Instrument, Span};

pub const LARGEST_BODY: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub method: Method,
    pub path: &'static str,
    pub scope: Scope,
    pub name: &'static str,
    pub most: Option<usize>,
}

impl Listed {
    fn of<E: Endpoint>() -> Self {
        Self {
            method: E::METHOD,
            path: E::PATH,
            scope: E::SCOPE,
            name: E::NAME,
            most: (!E::SENDS_A_FILE).then_some(E::MOST),
        }
    }
}

#[derive(Clone, Copy)]
enum IfNobodyWaits {
    GoesOn,
    Ends,
}

struct EndsWithIt(AbortHandle);

impl Drop for EndsWithIt {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub struct Routes {
    router: Router<Gateway>,
    all: Vec<Listed>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CameFrom(pub Option<IpAddr>);

impl Routes {
    pub fn open<E, F, A>(self, does: F) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<E::Answer>> + Send + 'static,
    {
        self.open_from(move |gateway, _, asked| does(gateway, asked))
    }

    pub fn open_from<E, F, A>(mut self, does: F) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, CameFrom, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<E::Answer>> + Send + 'static,
    {
        const {
            assert!(
                matches!(E::SCOPE, Scope::Anyone),
                "open is for who isn't let in yet"
            )
        };
        let answers = move |State(gateway): State<Gateway>, request: Request| {
            let does = does.clone();
            async move {
                Span::current().record("rpc.method", E::NAME);
                let from = request.extensions().get::<CameFrom>().copied();
                let from = from.unwrap_or_default();
                let answer = async { does(gateway, from, read(request).await?).await };
                answer
                    .await
                    .map_or_else(|error| problem(&error), |answer| said::<E>(&answer))
            }
        };
        self.adds_at::<E, _, _>(answers);
        self
    }

    fn adds_at<E, F, A>(&mut self, answers: F)
    where
        E: Endpoint,
        F: Fn(State<Gateway>, Request) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Response> + Send + 'static,
    {
        let method = MethodFilter::try_from(E::METHOD).expect("it's one of the usual methods");
        let most = match E::SENDS_A_FILE {
            true => DefaultBodyLimit::disable(),
            false => DefaultBodyLimit::max(E::MOST),
        };
        let route = on(method, answers).layer(most);
        let router = std::mem::take(&mut self.router);
        self.router = router.route(E::PATH, route);
        self.all.push(Listed::of::<E>());
    }

    pub fn on<E, F, A>(self, does: F) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, Caller, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<E::Answer>> + Send + 'static,
    {
        self.adds((does, IfNobodyWaits::GoesOn), |answer| said::<E>(&answer))
    }

    pub fn while_wanted<E, F, A>(self, does: F) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, Caller, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<E::Answer>> + Send + 'static,
    {
        self.adds((does, IfNobodyWaits::Ends), |answer| said::<E>(&answer))
    }

    fn adds<E, F, A>(
        mut self,
        (does, unwanted): (F, IfNobodyWaits),
        says: fn(E::Answer) -> Response,
    ) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, Caller, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<E::Answer>> + Send + 'static,
    {
        const {
            assert!(
                E::SCOPE.is_for_a_device() && !E::SENDS_A_FILE,
                "on is for a device that's let in, and what it says"
            )
        };
        let answers = move |State(gateway): State<Gateway>, request: Request| {
            let does = does.clone();
            async move {
                let answer = answered(gateway, request, (does, unwanted)).await;
                answer.map_or_else(|error| problem(&error), says)
            }
        };
        self.adds_at::<E, _, _>(answers);
        self
    }

    pub fn file<E, F, A>(self, does: F) -> Self
    where
        E: Endpoint<Answer = File>,
        F: Fn(Gateway, Caller, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<File>> + Send + 'static,
    {
        self.adds::<E, _, _>((does, IfNobodyWaits::GoesOn), |File { mime, bytes }| {
            kept_forever(&mime, bytes.0)
        })
    }

    pub fn takes_file<E, F, A>(mut self, does: F) -> Self
    where
        E: Endpoint<Answer = ()>,
        F: Fn(Gateway, Hidden, E, Body) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<()>> + Send + 'static,
    {
        const {
            assert!(
                matches!(E::SCOPE, Scope::Ticket) && E::SENDS_A_FILE,
                "takes_file is for who has a ticket, and sends a file"
            )
        };
        let answers = move |State(gateway): State<Gateway>, request: Request| {
            let does = does.clone();
            async move {
                Span::current().record("rpc.method", E::NAME);
                let answer = async {
                    let ticket = has_a_ticket(&gateway, &request)?;
                    let (parts, file) = request.into_parts();
                    let asked = read(Request::from_parts(parts, Body::empty())).await?;
                    does(gateway, ticket, asked, file).await
                };
                let answer = answer.await;
                answer.map_or_else(|error| problem(&error), |answer| said::<E>(&answer))
            }
        };
        self.adds_at::<E, _, _>(answers);
        self
    }

    pub fn takes_device_file<E, F, A>(mut self, does: F) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, Caller, E, Body) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<E::Answer>> + Send + 'static,
    {
        const {
            assert!(
                E::SCOPE.is_for_a_device() && E::SENDS_A_FILE,
                "takes_device_file is for a device that's let in, and streams a file"
            )
        };
        let answers = move |State(gateway): State<Gateway>, request: Request| {
            let does = does.clone();
            async move {
                Span::current().record("rpc.method", E::NAME);
                let answer = async {
                    let (parts, file) = request.into_parts();
                    let Admitted {
                        caller,
                        mut until_out,
                    } = let_ask::<E>(&gateway, &parts)?;
                    let _place = parts.extensions.get::<Arc<Place>>().cloned();
                    let (who, device) = (Authenticated::from(&caller), caller.device());
                    let is_out = async {
                        while until_out.changed().await.is_ok() {
                            if let Err(why) = lets_ask::<E>(&gateway, who) {
                                return why;
                            }
                        }
                        gateway.why_its_out(device)
                    };
                    let asked = read(Request::from_parts(parts, Body::empty())).await?;
                    unless(is_out, does(gateway.clone(), caller, asked, file)).await
                };
                answer
                    .await
                    .map_or_else(|error| problem(&error), |answer| said::<E>(&answer))
            }
        };
        self.adds_at::<E, _, _>(answers);
        self
    }

    pub fn tunnel<E, F, A>(mut self, begins: F) -> Self
    where
        E: Endpoint<Answer = Duplex>,
        F: Fn(Gateway, Caller, E, Body, Goes) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<Body>> + Send + 'static,
    {
        const {
            assert!(
                E::SCOPE.is_for_a_device() && E::SENDS_A_FILE,
                "a tunnel is for a device that's let in, and what it sends isn't read first"
            )
        };
        let answers = move |State(gateway): State<Gateway>, request: Request| {
            let begins = begins.clone();
            async move {
                Span::current().record("rpc.method", E::NAME);
                let (parts, sends) = request.into_parts();
                let began = async {
                    let Admitted {
                        caller,
                        mut until_out,
                    } = let_ask::<E>(&gateway, &parts)?;
                    let (who, asks) = (Authenticated::from(&caller), gateway.clone());
                    let is_out = Box::pin(async move {
                        while until_out.changed().await.is_ok() {
                            if lets_ask::<E>(&asks, who).is_err() {
                                return;
                            }
                        }
                    });
                    let asked = read(Request::from_parts(parts, Body::empty())).await?;
                    begins(gateway, caller, asked, sends, is_out).await
                };
                let began = began.await;
                began.map_or_else(|error| problem(&error), tunnelled)
            }
        };
        self.adds_at::<E, _, _>(answers);
        self
    }

    pub fn relay<R: Relay<To>, To: 'static>(self) -> Self {
        self.on(relayed::<R, To>)
    }

    pub fn and(mut self, others: Self) -> Self {
        self.router = self.router.merge(others.router);
        self.all.extend(others.all);
        self
    }

    pub fn all(&self) -> &[Listed] {
        &self.all
    }

    pub fn into_router(self) -> Router<Gateway> {
        self.router
    }
}

pub fn tunnelled(body: Body) -> Response {
    ([(header::CONTENT_TYPE, UNKNOWN_KIND)], body).into_response()
}

pub struct Admitted<C> {
    pub caller: C,
    pub until_out: watch::Receiver<()>,
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let header = headers.get(header::AUTHORIZATION)?;
    header.to_str().ok()?.strip_prefix("Bearer ")
}

fn is_known_now(extensions: &Extensions) {
    if let Some(ConnectInfo(guest)) = extensions.get::<ConnectInfo<UnauthSlot>>() {
        guest.is_known_now();
    }
}

pub fn has_a_ticket(gateway: &Gateway, request: &Request) -> Result<Hidden> {
    let ticket = bearer(request.headers()).ok_or(GatewayError::SignedOut)?;
    let ticket = Hidden(ticket.to_owned());
    if !gateway.with(|core| core.view().expects(&ticket)) {
        return Err(GatewayError::SignedOut);
    }
    is_known_now(request.extensions());
    Ok(ticket)
}

pub fn let_worker_in(gateway: &Gateway, parts: &Parts) -> Result<Admitted<WorkerCaller>> {
    admitted(gateway, parts, |who| gateway.admits_worker(who.device()))
}

pub fn let_ask<E: Endpoint>(gateway: &Gateway, parts: &Parts) -> Result<Admitted<Caller>> {
    admitted(gateway, parts, |who| lets_ask::<E>(gateway, who))
}

fn lets_ask<E: Endpoint>(gateway: &Gateway, who: Authenticated) -> Result<Caller> {
    gateway.with(|core| core.view().admits_to::<E>(who))
}

fn admitted<C>(
    gateway: &Gateway,
    parts: &Parts,
    lets_in: impl FnOnce(Authenticated) -> Result<C>,
) -> Result<Admitted<C>> {
    let token = bearer(&parts.headers).ok_or(GatewayError::SignedOut)?;
    let (who, until_out) = gateway.who_has(token)?;
    is_known_now(&parts.extensions);
    let caller = lets_in(who)?;
    Ok(Admitted { caller, until_out })
}

async fn answered<E, F, A>(
    gateway: Gateway,
    request: Request,
    (does, unwanted): (F, IfNobodyWaits),
) -> Result<E::Answer>
where
    E: Endpoint,
    F: Fn(Gateway, Caller, E) -> A,
    A: Future<Output = Result<E::Answer>> + Send + 'static,
{
    Span::current().record("rpc.method", E::NAME);
    let (parts, body) = request.into_parts();
    let Admitted {
        caller,
        mut until_out,
    } = let_ask::<E>(&gateway, &parts)?;
    let place = parts.extensions.get::<Arc<Place>>().cloned();
    let (who, device) = (Authenticated::from(&caller), caller.device());
    let is_out = async {
        while until_out.changed().await.is_ok() {
            if let Err(why) = lets_ask::<E>(&gateway, who) {
                return why;
            }
        }
        gateway.why_its_out(device)
    };
    tokio::pin!(is_out);
    let room = gateway.with(|core| core.view().room());
    let room = room.for_body(&parts.headers, E::MOST).await?;
    let asked = unless(&mut is_out, read(Request::from_parts(parts, body))).await?;
    let work = does(gateway.clone(), caller, asked);
    let work = async move {
        let _holds = (place, room);
        work.await
    };
    let work = tokio::spawn(work.in_current_span());
    let _ends = match unwanted {
        IfNobodyWaits::Ends => Some(EndsWithIt(work.abort_handle())),
        IfNobodyWaits::GoesOn => None,
    };
    heard(is_out, work).await
}

async fn unless<T>(
    is_out: impl Future<Output = GatewayError>,
    answer: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        why = is_out => Err(why),
        answer = answer => answer,
    }
}

async fn heard<T: 'static>(
    is_out: impl Future<Output = GatewayError>,
    work: JoinHandle<Result<T>>,
) -> Result<T> {
    let answer = async { work.await.map_err(io::Error::other)? };
    let says_nothing = TypeId::of::<T>() == TypeId::of::<()>();
    match says_nothing {
        true => answer.await,
        false => unless(is_out, answer).await,
    }
}

async fn read<E: Endpoint>(request: Request) -> Result<E> {
    let (mut parts, body) = request.into_parts();
    let unreadable = |why: String| GatewayError::Unreadable(why);
    let in_path = RawPathParams::from_request_parts(&mut parts, &()).await;
    let in_path = in_path.map_err(|error| unreadable(error.body_text()))?;
    let in_path = in_path
        .iter()
        .map(|(name, text)| (name.to_owned(), text.to_owned()));
    let (in_path, query): (Vec<_>, _) = (
        in_path.collect(),
        parts.uri.query().unwrap_or_default().to_owned(),
    );
    let body = Bytes::from_request(Request::from_parts(parts, body), &()).await;
    let body = body.map_err(|error| match error.status() {
        StatusCode::PAYLOAD_TOO_LARGE => GatewayError::TooLarge,
        _ => unreadable(error.body_text()),
    })?;
    endpoint::read(&in_path, &query, &body).map_err(unreadable)
}

pub fn file_headers(mime: &str, bytes: u64) -> HeaderMap {
    let mime = mime.parse();
    let mime = mime.unwrap_or(HeaderValue::from_static(UNKNOWN_KIND));
    let nosniff = HeaderValue::from_static("nosniff");
    HeaderMap::from_iter([
        (header::CONTENT_TYPE, mime),
        (header::CONTENT_LENGTH, bytes.into()),
        (header::X_CONTENT_TYPE_OPTIONS, nosniff),
    ])
}

pub fn keep_forever(headers: &mut HeaderMap) {
    let forever = HeaderValue::from_static("private, max-age=31536000, immutable");
    headers.insert(header::CACHE_CONTROL, forever);
}

fn kept_forever(mime: &str, bytes: Vec<u8>) -> Response {
    let mut headers = file_headers(mime, bytes.len() as u64);
    keep_forever(&mut headers);
    (headers, Body::from(bytes)).into_response()
}

fn said<E: Endpoint>(answer: &E::Answer) -> Response {
    let body = serde_json::to_vec(answer).expect("answers always serialize");
    with_status(E::MEANS, body)
}

fn with_status(means: Means, body: Vec<u8>) -> Response {
    let has_nothing_to_say = body == b"null";
    let status = match means {
        Means::Done if has_nothing_to_say => StatusCode::NO_CONTENT,
        Means::Done => StatusCode::OK,
        Means::Made => StatusCode::CREATED,
        Means::Begun => StatusCode::ACCEPTED,
    };
    match has_nothing_to_say {
        true => status.into_response(),
        false => (status, [(header::CONTENT_TYPE, "application/json")], body).into_response(),
    }
}

pub fn problem(error: &GatewayError) -> Response {
    let (code, detail) = (error.code(), error.to_string());
    let status = StatusCode::from_u16(code.status()).expect("each code has a real status");
    let moved = match error {
        GatewayError::Moved(to) => Some(&**to),
        _ => None,
    };
    let body = Detailed {
        r#type: "about:blank",
        title: status.canonical_reason().unwrap_or_default(),
        status: code.status(),
        detail: &detail,
        code,
        moved,
        blocked_by: error.blocked_by().to_vec(),
    };
    let body = serde_json::to_vec(&body).expect("problems always serialize");
    (status, [(header::CONTENT_TYPE, PROBLEM)], body).into_response()
}
