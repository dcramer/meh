pub use super::shared::api::Listed;
use super::{
    Gateway, GatewayError,
    components::{
        connectors, extensions, github, programs, skills::skill_archive_for_device,
        threads::described,
    },
    shared::{
        access::WorkerCaller,
        api::{
            Admitted, CameFrom, LARGEST_BODY, Routes, Sent, event as sent,
            hears_the_answer_while_sending, if_theres_room, let_worker_in, problem, stream,
            tunnelled,
        },
        streams::{hand_on, tunnel::join},
    },
    workflows::{
        self,
        for_agents::{self, AgentGateway},
    },
};
use axum::{
    Extension, Router,
    body::Bytes as Body,
    extract::{ConnectInfo, DefaultBodyLimit, MatchedPath, Request, State},
    http::{StatusCode, Uri, Version},
    middleware::{Next, from_fn, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{any, get, post},
    serve::Listener as _,
};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::conn::auto,
};
use meh_daemon_common::{git_request::GitRequest, ports, service_request::ServiceRequest};
use meh_link::{
    api::{
        ErrorCode, Linked, OLDEST_API, Problem, THREADS_AT_ONCE,
        agents::{self, AgentFile, AskForAgent},
        command_proxy,
        files::{ENCLOSED, GetEnclosed},
        gateway_migration::DATABASE,
        mcp, tunnel,
    },
    client::{IN_FLIGHT_PER_STREAM, TUNNEL_CONNECTION_WINDOW},
    listen::{Encrypted, Limits, UnauthLimiter, encrypt},
    pairing::PairError,
    rpc::RpcErrorKind,
    shared::setting::CantSet,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io,
    net::SocketAddr,
    pin::pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio_rustls::TlsAcceptor;
use tower_service::Service as _;
use tracing::{Instrument, field::Empty};

mod compression;
mod extract;
mod malformed_request;

use compression::compress_response;
use extract::{Json, Path, Query};

const QUIET: Duration = Duration::from_secs(15);
const PONG: Duration = Duration::from_secs(20);
const MOST_CONNECTIONS: usize = 2048;
const STRANGERS: Limits = Limits {
    from_one_address: 64,
    from_everywhere: 256,
    time: Duration::from_secs(30),
};

type Result<T> = std::result::Result<T, GatewayError>;

impl GatewayError {
    pub(super) fn code(&self) -> ErrorCode {
        match self {
            Self::UnknownRequest => ErrorCode::UnknownRequest,
            Self::Unreadable(_) => ErrorCode::Unreadable,
            Self::TooLarge => ErrorCode::TooLarge,
            Self::TooOld => ErrorCode::TooOld,
            Self::SignedOut => ErrorCode::SignedOut,
            Self::NotPaired | Self::Removed => ErrorCode::NotPaired,
            Self::Suspended => ErrorCode::Suspended,
            Self::Pairing(PairError::BadCode) => ErrorCode::BadCode,
            Self::Pairing(PairError::Mismatch) => ErrorCode::WrongCode,
            Self::Pairing(PairError::Expired) => ErrorCode::CodeOver,
            Self::SetUpAlready(_) => ErrorCode::AlreadySetUp,
            Self::NoThread => ErrorCode::NoThread,
            Self::CantSet(CantSet::Gone(_)) => ErrorCode::Gone,
            Self::CantSet(CantSet::Refused(_)) => ErrorCode::Refused,
            Self::Offline(_) => ErrorCode::Offline,
            Self::Moving(_) => ErrorCode::Moving,
            Self::Moved(_) => ErrorCode::Moved,
            Self::Busy => ErrorCode::Busy,
            Self::TooSlow(_) | Self::CutOff(_) => ErrorCode::TooSlow,
            Self::Worker(failure) => match failure.kind {
                RpcErrorKind::NoThread => ErrorCode::NoThread,
                RpcErrorKind::Gone | RpcErrorKind::Expired => ErrorCode::Gone,
                RpcErrorKind::Unreachable => ErrorCode::Offline,
                RpcErrorKind::TimedOut => ErrorCode::TooSlow,
                RpcErrorKind::TooOld => ErrorCode::DeviceTooOld,
                RpcErrorKind::NotARepository => ErrorCode::NotARepository,
                RpcErrorKind::NoModel => ErrorCode::NoModel,
                RpcErrorKind::NoPreview => ErrorCode::NoPreview,
                RpcErrorKind::Archived => ErrorCode::Archived,
                RpcErrorKind::Asked => ErrorCode::Asked,
                RpcErrorKind::MovedOn => ErrorCode::MovedOn,
                RpcErrorKind::NoMessage => ErrorCode::NoMessage,
                RpcErrorKind::Taken => ErrorCode::Taken,
                RpcErrorKind::NotYet => ErrorCode::Busy,
                RpcErrorKind::Other => ErrorCode::Refused,
            },
            Self::ChatGpt(_) | Self::SignIn(_) => ErrorCode::Refused,
            Self::Store(_) | Self::Io(_) => ErrorCode::Failed,
        }
    }
}

impl IntoResponse for GatewayError {
    fn into_response(self) -> Response {
        let (error, code) = (self.to_string(), self.code());
        let status = StatusCode::from_u16(code.status());
        let status = status.expect("each code has a real status");
        let blocked_by = self.blocked_by().to_vec();
        let moved = match self {
            Self::Moved(to) => Some(to),
            _ => None,
        };
        let code = Some(code);
        (
            status,
            Json(Problem {
                error,
                code,
                moved,
                blocked_by,
            }),
        )
            .into_response()
    }
}

#[derive(Clone)]
struct Member {
    caller: WorkerCaller,
    session: watch::Receiver<()>,
}

async fn only_workers(State(gateway): State<Gateway>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let Admitted { caller, until_out } = match let_worker_in(&gateway, &parts) {
        Ok(admitted) => admitted,
        Err(error) => return error.into_response(),
    };
    let (device, mut session) = (caller.device(), until_out.clone());
    parts.extensions.insert(Member {
        caller,
        session: until_out,
    });
    tokio::select! {
        biased;
        _ = session.changed() => gateway.why_its_out(device).into_response(),
        response = next.run(Request::from_parts(parts, body)) => response,
    }
}

pub fn router(gateway: Gateway, routes: Routes) -> Router {
    let workers = Router::new()
        .route(
            "/link/orders",
            get(orders).layer(from_fn(compress_response)),
        )
        .route("/link/reports", post(reports))
        .route("/link/streams/{to}", post(streamed))
        .route(tunnel::WORKER_PATH, post(tunnels))
        .route(ENCLOSED, get(enclosed))
        .route("/link/skills/{sum}", get(files_of_skills))
        .route("/link/extensions/{mark}", get(files_of_extension))
        .route("/link/builds/{sum}", get(build_file))
        .route(agents::PATH, get(agent))
        .route(DATABASE, get(database))
        .route(mcp::PATH, post(connector))
        .route(command_proxy::PATH, any(proxy_service_request))
        .route("/link/git/{owner}/{repository}", get(carries))
        .route("/link/git/{owner}/{repository}/{*rest}", any(carry))
        .layer(DefaultBodyLimit::max(LARGEST_BODY))
        .route_layer(from_fn_with_state(gateway.clone(), only_workers));
    workers
        .merge(routes.into_router().route_layer(from_fn(compress_response)))
        .fallback(nothing_here)
        .method_not_allowed_fallback(nothing_here)
        .layer(from_fn_with_state(gateway.clone(), if_theres_room))
        .layer(from_fn(hears_the_answer_while_sending))
        .layer(from_fn(traced))
        .with_state(gateway)
}

async fn traced(request: Request, next: Next) -> Response {
    let method = request.method().as_str();
    let route = request.extensions().get::<MatchedPath>();
    let route = route.map(MatchedPath::as_str);
    let from = request.headers().get("traceparent");
    let from = from.and_then(|value| value.to_str().ok());
    let span = tracing::info_span!(
        "http.server",
        sentry.op = "http.server",
        sentry.name = format!("{method} {}", route.unwrap_or_default()).trim_end(),
        sentry.trace = meh_telemetry::resume(from),
        otel.kind = "server",
        otel.status_code = Empty,
        "error.type" = Empty,
        http.request.method = method,
        http.route = route,
        http.response.status_code = Empty,
        rpc.method = Empty,
        url.scheme = "https",
        url.path = request.uri().path(),
        network.protocol.version = match request.version() {
            Version::HTTP_2 => "2",
            _ => "1.1",
        },
    );
    let began = Instant::now();
    let mut response = next.run(request).instrument(span.clone()).await;
    let took = format!("meh;dur={:.1}", began.elapsed().as_secs_f64() * 1000.0);
    if let Ok(took) = took.parse() {
        response.headers_mut().insert("server-timing", took);
    }
    let status = response.status();
    span.record("http.response.status_code", status.as_u16());
    if status.is_server_error() {
        meh_telemetry::failed(&span, status.as_str());
    }
    response
}

pub fn routes() -> Routes {
    workflows::requests::routes()
}

async fn nothing_here(uri: Uri) -> Response {
    match api_version(uri.path()) {
        Some(asked) if asked < OLDEST_API => GatewayError::TooOld.into_response(),
        Some(2) if is_from_an_older_app(uri.path()) => problem(&GatewayError::TooOld),
        Some(2) => problem(&GatewayError::UnknownRequest),
        _ => GatewayError::UnknownRequest.into_response(),
    }
}

fn is_from_an_older_app(path: &str) -> bool {
    let mut parts = path.split('/').skip(2);
    parts.next() == Some("devices") && parts.nth(1) == Some("sign-ins")
}

fn api_version(path: &str) -> Option<u32> {
    path.strip_prefix("/v")?.split('/').next()?.parse().ok()
}

async fn carries(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Path((owner, repository)): Path<(String, String)>,
) -> Json<bool> {
    Json(github::carries(
        &gateway,
        member.caller.device(),
        &format!("{owner}/{repository}"),
    ))
}

async fn carry(
    State(gateway): State<Gateway>,
    Extension(Member { caller, session }): Extension<Member>,
    Path((owner, repository, rest)): Path<(String, String, String)>,
    request: Request,
) -> Result<Response> {
    let (parts, body) = request.into_parts();
    let request = GitRequest {
        method: parts.method,
        repository: format!("{owner}/{repository}"),
        path: rest,
        query: parts.uri.query().map(str::to_owned),
        headers: parts.headers,
        body,
    };
    github::carry(gateway, caller.device(), Some(session), request).await
}

async fn proxy_service_request(
    State(gateway): State<Gateway>,
    Extension(Member { caller, session }): Extension<Member>,
    Query(asked): Query<command_proxy::CommandProxyRequest>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let request = ServiceRequest {
        target: asked,
        method: parts.method,
        headers: parts.headers,
        body,
    };
    connectors::proxy_request(gateway, caller.device(), Some(session), request).await
}

async fn streamed(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Path(to): Path<String>,
    request: Request,
) {
    hand_on(&gateway, member.caller.device(), &to, request.into_body()).await;
}

async fn tunnels(
    State(gateway): State<Gateway>,
    Extension(Member {
        caller,
        mut session,
    }): Extension<Member>,
    Path(to): Path<String>,
    request: Request,
) -> Result<Response> {
    let is_out = Box::pin(async move {
        let _ = session.changed().await;
    });
    let sends = request.into_body();
    let hears = join(&gateway, caller.device(), &to, sends, is_out).await?;
    Ok(tunnelled(hears))
}

async fn enclosed(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Query(asked): Query<GetEnclosed>,
) -> Result<Response> {
    let its =
        for_agents::enclosed(&AgentGateway::new(gateway, member.caller.device()), asked).await?;
    let Sent { headers, body } = described(its);
    Ok((headers, body).into_response())
}

async fn files_of_skills(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Path(sum): Path<String>,
) -> Result<Response> {
    let files = skill_archive_for_device(gateway, member.caller, sum).await?;
    Ok(Body::from(files).into_response())
}

async fn files_of_extension(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Path(mark): Path<String>,
) -> Result<Response> {
    let files = extensions::files_for_device(gateway, member.caller, mark).await?;
    Ok(Body::from(files).into_response())
}

async fn build_file(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Path(sum): Path<String>,
) -> Result<Response> {
    crate::components::updates::build_file(gateway, member.caller.device(), member.session, sum)
        .await
}

async fn agent(
    State(gateway): State<Gateway>,
    Query(asked): Query<AskForAgent>,
) -> Result<Json<AgentFile>> {
    programs::agent_file(&gateway, asked).await.map(Json)
}

async fn database(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
) -> Result<Response> {
    Ok(gateway
        .take_database(member.caller.device())
        .await?
        .into_response())
}

async fn orders(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Query(as_one_that): Query<mcp::Links>,
) -> Response {
    let Member {
        caller,
        mut session,
    } = member;
    let worker = caller.device();
    let (out, received) = mpsc::channel(64);
    let (link, mut orders) = gateway.links_as(worker, as_one_that);
    let linked = Linked {
        link,
        threads_at_once: Some(THREADS_AT_ONCE),
        knows_chats: true,
    };
    tokio::spawn(async move {
        let follow = async {
            if out.send(sent(&linked)).await.is_err() {
                return;
            }
            loop {
                let order = tokio::select! {
                    order = orders.recv() => order,
                    () = out.closed() => return,
                };
                let Some(order) = order else { return };
                if out.send(sent(&order)).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            () = follow => {}
            _ = session.changed() => {}
            () = gateway.stops_answering() => return,
        }
        gateway.unlink(worker, link);
    });
    stream(received)
}

async fn connector(
    State(gateway): State<Gateway>,
    Extension(Member { caller, session }): Extension<Member>,
    Query(asked): Query<mcp::AskConnector>,
    Json(message): Json<Value>,
) -> Response {
    if message["id"].is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    crate::workflows::extension_tools::serve(gateway, caller.device(), session, asked, message)
}

#[derive(Deserialize)]
struct Loose {
    link: u64,
    reports: Vec<Value>,
}

async fn reports(
    State(gateway): State<Gateway>,
    Extension(member): Extension<Member>,
    Json(Loose { link, reports }): Json<Loose>,
) -> Result<Json<bool>> {
    gateway
        .hears(member.caller.device(), link, reports)
        .map(Json)
}

async fn stop(stops: &mut watch::Receiver<bool>) {
    let _ = stops.wait_for(|stops| *stops).await;
}

async fn answers(
    mut encrypted: Encrypted,
    router: Router,
    room: Arc<Semaphore>,
    mut stops: watch::Receiver<bool>,
) {
    let mut server = auto::Builder::new(TokioExecutor::new());
    server
        .http2()
        .enable_connect_protocol()
        .timer(TokioTimer::new())
        .keep_alive_interval(QUIET)
        .keep_alive_timeout(PONG)
        .initial_stream_window_size(IN_FLIGHT_PER_STREAM)
        .initial_connection_window_size(TUNNEL_CONNECTION_WINDOW);
    loop {
        let Ok(place) = room.clone().acquire_owned().await else {
            return;
        };
        let (connection, address) = tokio::select! {
            accepted = encrypted.accept() => accepted,
            () = stop(&mut stops) => return,
        };
        let (guest, router) = (connection.guest().clone(), router.clone());
        let from = CameFrom(Some(address.ip().to_canonical()));
        let answers = service_fn(move |mut request: axum::http::Request<Incoming>| {
            request.extensions_mut().insert(ConnectInfo(guest.clone()));
            request.extensions_mut().insert(from);
            router.clone().call(request)
        });
        let (server, mut stops) = (server.clone(), stops.clone());
        tokio::spawn(async move {
            let _place = place;
            let connection = TokioIo::new(connection);
            let mut serving = pin!(server.serve_connection_with_upgrades(connection, answers));
            let ended = tokio::select! {
                ended = serving.as_mut() => ended,
                () = stop(&mut stops) => {
                    serving.as_mut().graceful_shutdown();
                    serving.await
                }
            };
            if let Err(error) = ended {
                tracing::debug!("exception.message" = %error, "a connection ended");
            }
        });
    }
}

pub async fn serve(
    gateway: Gateway,
    router: Router,
    addresses: &[SocketAddr],
) -> io::Result<Vec<SocketAddr>> {
    if let Some(open) = addresses
        .iter()
        .find(|address| address.ip().is_unspecified())
    {
        let error = format!("{open} would listen on every network. Name the address to use");
        return Err(io::Error::new(io::ErrorKind::InvalidInput, error));
    }
    let mut tls = gateway
        .certificate()
        .server_config()
        .map_err(io::Error::other)?;
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let tls = TlsAcceptor::from(Arc::new(tls));
    let strangers = UnauthLimiter::new(STRANGERS);
    let room = Arc::new(Semaphore::new(MOST_CONNECTIONS));
    let mut listening = vec![];
    for address in addresses {
        let encrypted = encrypt(
            ports::listen(*address)?,
            tls.clone(),
            Some(strangers.clone()),
        )?;
        listening.push(encrypted.address);
        let stops = gateway.0.stops_answering.subscribe();
        tokio::spawn(answers(encrypted, router.clone(), room.clone(), stops));
    }
    Ok(listening)
}

impl Gateway {
    pub async fn stops_answering(&self) {
        stop(&mut self.0.stops_answering.subscribe()).await;
    }

    pub async fn finishes_answers(&self, limit: Duration) {
        self.0.stops_answering.send_replace(true);
        let all_ended = self.0.stops_answering.closed();
        let _ = tokio::time::timeout(limit, all_ended).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{
        Endpoint, GatewayRequest, gateway_rpc, thread_rpc,
        updates::{GetBuildPart, GiveBuildPart},
        views::WaitForViews,
    };
    use meh_proto::id::ThreadId;
    use serde_json::json;
    use std::collections::BTreeMap;

    const DOCS: &str = include_str!("../../../web/site/src/content/docs/docs/api.mdx");

    #[test]
    fn what_waits_for_news_or_carries_a_build_starts_no_trace() {
        fn name<E: Endpoint>() -> String {
            format!("{} {}", E::METHOD, E::PATH)
        }
        let thread = ThreadId::made_at(1);
        let see = thread_rpc::SeeScreens { after: 0 };
        let watch = thread_rpc::WatchFolder { watched: vec![] };
        for name in [
            name::<WaitForViews>(),
            name::<GiveBuildPart>(),
            name::<GetBuildPart>(),
            GatewayRequest::from(gateway_rpc::Thread::new(thread, see)).method(),
            GatewayRequest::from(gateway_rpc::Thread::new(thread, watch)).method(),
        ] {
            assert!(meh_telemetry::is_untraced(&name), "{name}");
        }
    }

    #[test]
    fn the_docs_say_what_each_code_is() {
        let rows = DOCS.lines().filter_map(|line| {
            let mut cells = line.strip_prefix("| `")?.split('|');
            let code = cells.next()?.trim().strip_suffix('`')?;
            Some((code.to_owned(), cells.next()?.trim().parse::<u16>().ok()?))
        });
        let codes = ErrorCode::ALL.iter().map(|code| {
            let name = json!(code).as_str().unwrap().to_owned();
            (name, code.status())
        });
        let (rows, codes): (BTreeMap<_, _>, BTreeMap<_, _>) = (rows.collect(), codes.collect());
        assert_eq!(rows, codes);
    }
}
