pub use super::shared::api::Listed;
use super::{
    Gateway, GatewayError,
    access::scopes_of,
    changes::Signed,
    components::{
        skills,
        usage::{get_thread_usage, get_usage},
    },
    following::Asked,
    shared::{
        access,
        api::{Admitted, bearer, let_in, problem},
    },
    together,
};
use crate::{
    moving::{self, moving_out, stepping_in},
    passage::Errand,
    ports,
};
use axum::{
    Router,
    body::Bytes as Body,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, MatchedPath, Request, State},
    http::{HeaderMap, StatusCode, Uri, Version, header, request::Parts},
    middleware::{Next, from_fn, from_fn_with_state},
    response::{
        IntoResponse, Response,
        sse::{Event as Sent, KeepAlive, Sse},
    },
    routing::{any, get, post},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        AddProfiles, AddProject, AskedUpdate, BecomeWorker, BuildPart, BuildTaken, ChatGptStarted,
        ErrorCode, Expect, Expected, FinishChatGpt, FinishSignIn, ForThread, GitHubRepository,
        Index, Linked, MoveGateway, Moved, NewestAgent, News, OLDEST_API, OfferBuilds, Offered,
        PairFinish, PairStart, Problem, Report, SetSecret, Settle, SignIn, SignInStarted,
        SignedOut, SkillsThere, StartChatGpt, StartSignIn, StartThread, TakeIn, TakeSecrets,
        TurnPage, UpdateDevices, WantCode, WantSkills, WhichAgent, WorkerCommand,
        skills::{CheckSkills, UpdateSkills},
        tools::ConnectorTools,
        usage::{GetThreadUsage, GetUsage, ThreadUsed, UsageKept},
    },
    client::{SYSTEM, USER_AGENT},
    listen::{Guest, Limits, Strangers, encrypt},
    load::LoadReport,
    notification::ForNotifications,
    pairing::PairError,
    release::Version as Release,
    search::{Results, Search},
    shared::{Refused, setting::CantSet},
};
use meh_proto::{
    event::Event,
    id::{BlobId, ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    known::Known,
    outline::Turn,
    pr::{PrDetail, PrId},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    convert::Infallible,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_rustls::TlsAcceptor;
use tracing::{Instrument, Span, field::Empty};

mod extract;

use extract::{Json, Path, Query};

const KEEP_ALIVE: Duration = Duration::from_secs(15);
const SMALL: usize = 16 * 1024;
const LARGE: usize = 64 * 1024 * 1024;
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
            Self::NotPaired | Self::Refused(Refused::NotAMember | Refused::Removed) => {
                ErrorCode::NotPaired
            }
            Self::Suspended => ErrorCode::Suspended,
            Self::Refused(Refused::BadSignature) => ErrorCode::BadSignature,
            Self::Refused(Refused::Unreadable | Refused::TooFarAhead(_)) => {
                ErrorCode::ChangeRefused
            }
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
            Self::TooSlow(_) => ErrorCode::TooSlow,
            Self::Worker(failure) => match failure.kind {
                FailureKind::NoThread => ErrorCode::NoThread,
                FailureKind::Unreachable => ErrorCode::Offline,
                FailureKind::TimedOut => ErrorCode::TooSlow,
                FailureKind::TooOld => ErrorCode::DeviceTooOld,
                FailureKind::NotARepository => ErrorCode::NotARepository,
                FailureKind::NoModel => ErrorCode::NoModel,
                FailureKind::Other => ErrorCode::Refused,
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
        let moved = match self {
            Self::Moved(to) => Some(to),
            _ => None,
        };
        let code = Some(code);
        (status, Json(Problem { error, code, moved })).into_response()
    }
}

#[derive(Clone)]
struct Member {
    caller: access::Caller,
    session: watch::Receiver<()>,
}

async fn only_members(State(gateway): State<Gateway>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let route = parts.extensions.get::<MatchedPath>();
    let route = route.map_or("", MatchedPath::as_str);
    let scopes = scopes_of(&parts.method, route);
    let Admitted { caller, until_out } = match let_in(&gateway, &parts, scopes) {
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

fn member(parts: &Parts) -> Result<&Member> {
    parts.extensions.get().ok_or(GatewayError::SignedOut)
}

struct Caller(DeviceId);

impl FromRequestParts<Gateway> for Caller {
    type Rejection = GatewayError;

    async fn from_request_parts(parts: &mut Parts, _: &Gateway) -> Result<Self> {
        member(parts).map(|member| Self(member.caller.device()))
    }
}

struct Admits(access::Caller);

impl FromRequestParts<Gateway> for Admits {
    type Rejection = GatewayError;

    async fn from_request_parts(parts: &mut Parts, _: &Gateway) -> Result<Self> {
        member(parts).map(|member| Self(member.caller.clone()))
    }
}

struct UntilRemoved(watch::Receiver<()>);

impl FromRequestParts<Gateway> for UntilRemoved {
    type Rejection = GatewayError;

    async fn from_request_parts(parts: &mut Parts, _: &Gateway) -> Result<Self> {
        member(parts).map(|member| Self(member.session.clone()))
    }
}

pub fn router(gateway: Gateway) -> Router {
    let open = Router::new()
        .route("/v1/pair/start", post(pair_start))
        .route("/v1/pair/finish", post(pair_finish))
        .route("/v1/challenge", post(challenge))
        .route("/v1/token", post(sign_in))
        .layer(DefaultBodyLimit::max(SMALL));
    let members = Router::new()
        .route("/v1/codes", post(new_code))
        .route("/v1/index", get(index))
        .route("/v1/news", get(news))
        .route("/v1/changes", post(change))
        .route("/v1/audit", get(audit))
        .route(
            "/v1/notifications",
            get(notifications).post(change_notifications),
        )
        .route("/v1/here", post(here))
        .route("/v1/threads", post(start))
        .route("/v1/threads/{thread}", post(command))
        .route("/v1/threads/{thread}/log", get(log))
        .route("/v1/threads/{thread}/events", get(events))
        .route("/v1/threads/{thread}/turns", get(turns))
        .route("/v1/threads/{thread}/usage", get(thread_used))
        .route("/v1/threads/{thread}/turns/{at}", get(turn))
        .route("/v1/threads/{thread}/blobs/{blob}", get(blob))
        .route("/v1/search", get(search))
        .route("/v1/usage", get(usage))
        .route("/v1/workers/{worker}", post(worker))
        .route("/v1/workers/{worker}/load", get(load))
        .route("/v1/builds", post(offer_builds))
        .route("/v1/builds/{sum}", post(take_build_part))
        .route("/v1/updates", post(update_devices))
        .route("/v1/agents/check", post(check_agent))
        .route("/v1/agents/update", post(update_agent))
        .route("/v1/projects", post(add_project))
        .route("/v1/profiles", post(add_profiles))
        .route("/v1/projects/{project}/secrets", post(set_secret))
        .route(
            "/v1/connectors/{connector}/secrets",
            post(set_connector_secret),
        )
        .route("/v1/connectors/{connector}/import", post(take_secrets))
        .route("/v1/connectors/{connector}/sign-in", post(begin_sign_in))
        .route(
            "/v1/connectors/{connector}/sign-in/finish",
            post(finish_sign_in),
        )
        .route(
            "/v1/connectors/{connector}/sign-out",
            post(sign_out_of_connector),
        )
        .route("/v1/connectors/{connector}/look", post(look_at_connector))
        .route("/v1/connectors/{connector}/tools", get(connector_tools))
        .route("/v1/gateway", post(move_gateway))
        .route("/v1/gateway/out", post(move_out))
        .route("/v1/gateway/expect", post(expect))
        .route("/v1/gateway/worker", post(become_worker))
        .route("/v1/gateway/settle", post(settle))
        .route("/v1/chatgpt", post(begin_chatgpt))
        .route("/v1/chatgpt/finish", post(finish_chatgpt))
        .route("/v1/github", post(begin_github))
        .route("/v1/github/finish", post(finish_github))
        .route("/v1/github/leave", post(leave_github))
        .route("/v1/repositories", get(repositories))
        .route("/v1/skills", post(skills_there))
        .route("/v1/skills/check", post(check_skills))
        .route("/v1/skills/update", post(update_skills))
        .route("/v1/icons", post(look_for_icons))
        .route("/v1/icons/{sum}", get(icon))
        .route("/v1/pulls/{owner}/{repository}/{number}", get(pull_request))
        .route("/v1/terminals/{terminal}", get(terminal))
        .route("/link/orders", get(orders))
        .route("/link/reports", post(reports))
        .route("/link/skills/{sum}", get(pack))
        .route("/link/git/{owner}/{repository}", get(carries))
        .route("/link/git/{owner}/{repository}/{*rest}", any(carry))
        .layer(DefaultBodyLimit::max(LARGE))
        .route_layer(from_fn_with_state(gateway.clone(), only_members));
    let expected = Router::new()
        .route("/v1/gateway/take", post(take_in))
        .layer(DefaultBodyLimit::max(LARGE));
    open.merge(members)
        .merge(expected)
        .merge(together::requests::routes().into_router())
        .fallback(nothing_here)
        .method_not_allowed_fallback(nothing_here)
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

pub fn requests() -> Vec<Listed> {
    together::requests::routes().all().to_vec()
}

async fn nothing_here(uri: Uri) -> Response {
    match api_version(uri.path()) {
        Some(asked) if asked < OLDEST_API => GatewayError::TooOld.into_response(),
        Some(2) => problem(&GatewayError::UnknownRequest),
        _ => GatewayError::UnknownRequest.into_response(),
    }
}

fn api_version(path: &str) -> Option<u32> {
    path.strip_prefix("/v")?.split('/').next()?.parse().ok()
}

async fn pair_start(
    State(gateway): State<Gateway>,
    Json(start): Json<PairStart>,
) -> Result<Response> {
    Ok(Json(gateway.pair_start(&start)?).into_response())
}

async fn pair_finish(
    State(gateway): State<Gateway>,
    Json(finish): Json<PairFinish>,
) -> Result<Response> {
    Ok(Json(gateway.pair_finish(&finish)?).into_response())
}

async fn challenge(State(gateway): State<Gateway>) -> Response {
    Json(gateway.challenge()).into_response()
}

async fn sign_in(State(gateway): State<Gateway>, Json(sign_in): Json<SignIn>) -> Result<Response> {
    Ok(Json(gateway.sign_in(&sign_in)?).into_response())
}

async fn new_code(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(want): Json<WantCode>,
) -> Result<Response> {
    let Some(code) = want.code else {
        return Ok(Json(gateway.new_code_for(device, want.kind)?).into_response());
    };
    gateway.accept_code(device, code.parse()?)?;
    Ok(Json(()).into_response())
}

async fn index(State(gateway): State<Gateway>, Caller(device): Caller) -> Result<Json<Index>> {
    gateway.index_for(device).map(Json)
}

async fn change(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(changes): Json<Vec<Signed>>,
) -> Result<Json<()>> {
    gateway.change(device, &changes).map(Json)
}

#[derive(Deserialize)]
struct Limit {
    #[serde(default = "Limit::usual")]
    limit: u32,
}

impl Limit {
    fn usual() -> u32 {
        200
    }
}

async fn audit(
    State(gateway): State<Gateway>,
    _: Caller,
    Query(Limit { limit }): Query<Limit>,
) -> Result<Response> {
    Ok(Json(gateway.audited(limit)?).into_response())
}

async fn usage(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Query(asked): Query<GetUsage>,
) -> Result<Json<UsageKept>> {
    get_usage(gateway, caller, asked).await.map(Json)
}

async fn thread_used(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(thread): Path<ThreadId>,
) -> Result<Json<ThreadUsed>> {
    let asked = GetThreadUsage { thread };
    get_thread_usage(gateway, caller, asked).await.map(Json)
}

#[derive(Deserialize)]
struct Older {
    before: Option<String>,
    #[serde(default = "Older::usual")]
    limit: usize,
}

impl Older {
    fn usual() -> usize {
        50
    }
}

async fn notifications(
    State(gateway): State<Gateway>,
    _: Caller,
    Query(older): Query<Older>,
) -> Result<Response> {
    let page = gateway.notifications(older.before.as_deref(), older.limit)?;
    Ok(Json(page).into_response())
}

async fn change_notifications(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(change): Json<ForNotifications>,
) -> Result<Json<()>> {
    gateway.change_notifications(device, change).await.map(Json)
}

async fn here(State(gateway): State<Gateway>, Caller(device): Caller) -> Json<()> {
    gateway.is_here(device);
    Json(())
}

async fn start(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(start): Json<StartThread>,
) -> Result<Json<ThreadId>> {
    let starting = async move { gateway.start(device, start).await };
    let started = tokio::spawn(starting.in_current_span()).await;
    started.map_err(io::Error::other)?.map(Json)
}

async fn command(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(thread): Path<ThreadId>,
    Json(command): Json<ForThread>,
) -> Result<Json<Value>> {
    Span::current().record("rpc.method", command.method());
    let telling = async move { gateway.command(device, thread, command).await };
    let told = tokio::spawn(telling.in_current_span()).await;
    told.map_err(io::Error::other)?.map(Json)
}

async fn worker(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(worker): Path<DeviceId>,
    Json(command): Json<WorkerCommand>,
) -> Result<Json<Value>> {
    Span::current().record("rpc.method", command.method());
    gateway.may_tell_worker(device, &command)?;
    gateway
        .command_worker(device, worker, command)
        .await
        .map(Json)
}

async fn load(
    State(gateway): State<Gateway>,
    _: Caller,
    Path(worker): Path<DeviceId>,
) -> Result<Json<LoadReport>> {
    gateway.load_of(worker).map(Json)
}

async fn offer_builds(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(offer): Json<OfferBuilds>,
) -> Result<Json<Offered>> {
    gateway.offer_builds(device, offer).map(Json)
}

async fn take_build_part(
    State(gateway): State<Gateway>,
    _: Caller,
    Path(sum): Path<String>,
    Json(part): Json<BuildPart>,
) -> Result<Json<BuildTaken>> {
    let taking = async move { gateway.take_build_part(&sum, &part).await };
    let taken = tokio::spawn(taking.in_current_span()).await;
    taken.map_err(io::Error::other)?.map(Json)
}

async fn update_devices(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(UpdateDevices { devices }): Json<UpdateDevices>,
) -> Result<Json<BTreeMap<DeviceId, AskedUpdate>>> {
    gateway.may_update(device, &devices)?;
    let updating = async move { gateway.update_devices(device, devices).await };
    let updated = tokio::spawn(updating.in_current_span()).await;
    updated.map_err(io::Error::other)?.map(Json)
}

async fn check_agent(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(WhichAgent { harness }): Json<WhichAgent>,
) -> Result<Json<NewestAgent>> {
    let checking = async move { gateway.check_agent(device, harness).await };
    let checked = tokio::spawn(checking.in_current_span()).await;
    checked.map_err(io::Error::other)?.map(Json)
}

async fn update_agent(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(WhichAgent { harness }): Json<WhichAgent>,
) -> Result<Json<BTreeMap<DeviceId, String>>> {
    let updating = async move { gateway.update_agent(device, harness).await };
    let updated = tokio::spawn(updating.in_current_span()).await;
    updated.map_err(io::Error::other)?.map(Json)
}

async fn add_project(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(add): Json<AddProject>,
) -> Result<Json<ProjectId>> {
    gateway.may_add(device, &add.from)?;
    let adding = async move { gateway.add_project(device, add).await };
    let added = tokio::spawn(adding.in_current_span()).await;
    added.map_err(io::Error::other)?.map(Json)
}

async fn add_profiles(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(add): Json<AddProfiles>,
) -> Result<Json<Vec<ProfileId>>> {
    gateway.add_profiles(device, add).map(Json)
}

async fn move_gateway(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(MoveGateway { to }): Json<MoveGateway>,
) -> Result<Json<Moved>> {
    let moving = tokio::spawn(moving::hand_over(gateway, device, to));
    let moved = moving.await.map_err(io::Error::other)?;
    moved.map(Json)
}

async fn move_out(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(expected): Json<Expected>,
) -> Result<Json<Moved>> {
    let moving = tokio::spawn(moving_out::move_out(gateway, device, expected));
    let moved = moving.await.map_err(io::Error::other)?;
    moved.map(Json)
}

async fn expect(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(Expect { from }): Json<Expect>,
) -> Result<Json<Expected>> {
    gateway.expect(device, from).map(Json)
}

async fn become_worker(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(ask): Json<BecomeWorker>,
) -> Result<Json<DeviceId>> {
    let joining = tokio::spawn(stepping_in::become_worker(gateway, device, ask));
    let joined = joining.await.map_err(io::Error::other)?;
    joined.map(Json)
}

struct HasTicket;

impl FromRequestParts<Gateway> for HasTicket {
    type Rejection = GatewayError;

    async fn from_request_parts(parts: &mut Parts, gateway: &Gateway) -> Result<Self> {
        let ticket = bearer(parts).filter(|ticket| gateway.expects(ticket));
        ticket.ok_or(GatewayError::SignedOut)?;
        if let Some(ConnectInfo(guest)) = parts.extensions.get::<ConnectInfo<Guest>>() {
            guest.is_known_now();
        }
        Ok(Self)
    }
}

async fn take_in(
    State(gateway): State<Gateway>,
    _: HasTicket,
    Json(take): Json<TakeIn>,
) -> Result<Json<()>> {
    let renews = gateway.clone();
    let _still = renews.stands_still().await;
    let taking = meh_telemetry::blocking(move || moving_out::take_in(&gateway, &take));
    taking.await.map_err(io::Error::other)?.map(Json)
}

async fn settle(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(Settle { stays }): Json<Settle>,
) -> Result<Json<()>> {
    moving_out::settle(&gateway, device, stays).map(Json)
}

async fn set_secret(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(project): Path<ProjectId>,
    Json(secret): Json<SetSecret>,
) -> Result<Json<()>> {
    gateway
        .set_secret(device, project, &secret.name, &secret.value)
        .map(Json)
}

async fn set_connector_secret(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(secret): Json<SetSecret>,
) -> Result<Json<()>> {
    gateway
        .set_connector_secret(device, connector, &secret.name, &secret.value)
        .map(Json)
}

async fn take_secrets(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(take): Json<TakeSecrets>,
) -> Result<Json<()>> {
    let taken = gateway.take_secrets(device, connector, take).await;
    taken.map(Json)
}

async fn begin_sign_in(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(start): Json<StartSignIn>,
) -> Result<Json<SignInStarted>> {
    let begun = gateway.begin_sign_in(device, connector, start).await;
    begun.map(Json)
}

async fn finish_sign_in(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
    Json(finish): Json<FinishSignIn>,
) -> Result<Json<()>> {
    let finished = gateway.finish_sign_in(device, connector, finish).await;
    finished.map(Json)
}

async fn sign_out_of_connector(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
) -> Result<Json<SignedOut>> {
    let ended = gateway.sign_out_of_connector(device, connector).await;
    ended.map(Json)
}

async fn look_at_connector(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(connector): Path<ConnectorId>,
) -> Result<Json<Value>> {
    let looked = gateway.look_at_connector(device, connector).await;
    looked.map(Json)
}

async fn connector_tools(
    State(gateway): State<Gateway>,
    _: Caller,
    Path(connector): Path<ConnectorId>,
) -> Result<Json<ConnectorTools>> {
    gateway.tools_of(connector).map(Json)
}

async fn begin_chatgpt(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(start): Json<StartChatGpt>,
) -> Result<Json<ChatGptStarted>> {
    gateway.begin_chatgpt(device, start).await.map(Json)
}

async fn finish_chatgpt(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(finish): Json<FinishChatGpt>,
) -> Result<Json<Value>> {
    gateway.finish_chatgpt(device, finish).await.map(Json)
}

async fn begin_github(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(start): Json<StartSignIn>,
) -> Result<Json<SignInStarted>> {
    gateway.begin_github(device, start).map(Json)
}

async fn finish_github(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Json(finish): Json<FinishSignIn>,
) -> Result<Json<()>> {
    gateway.finish_github(device, finish).await.map(Json)
}

async fn leave_github(State(gateway): State<Gateway>, Caller(device): Caller) -> Result<Json<()>> {
    gateway.leave_github(device).await.map(Json)
}

async fn carries(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path((owner, repository)): Path<(String, String)>,
) -> Json<bool> {
    Json(gateway.carries(device, &format!("{owner}/{repository}")))
}

async fn carry(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path((owner, repository, rest)): Path<(String, String, String)>,
    request: Request,
) -> Result<Response> {
    let (parts, body) = request.into_parts();
    let errand = Errand {
        method: parts.method,
        repository: format!("{owner}/{repository}"),
        rest,
        query: parts.uri.query().map(str::to_owned),
        headers: parts.headers,
        body,
    };
    gateway.carry(device, errand).await
}

async fn skills_there(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(WantSkills { of, wait }): Json<WantSkills>,
) -> Result<Json<SkillsThere>> {
    skills::there(gateway, caller, of, wait).await.map(Json)
}

async fn check_skills(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(asked): Json<CheckSkills>,
) -> Result<Json<()>> {
    for look in skills::check_now(&gateway, &caller, asked)? {
        let _ = look.ends().await;
    }
    Ok(Json(()))
}

async fn update_skills(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Json(update): Json<UpdateSkills>,
) -> Result<Json<()>> {
    skills::update(gateway, caller, update).await.map(Json)
}

async fn pack(
    State(gateway): State<Gateway>,
    Admits(caller): Admits,
    Path(sum): Path<String>,
) -> Result<Response> {
    let pack = skills::pack_for(gateway, caller, sum).await?;
    Ok(Body::from(pack).into_response())
}

async fn repositories(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Query(AtMost { at_most }): Query<AtMost>,
) -> Result<Json<Known<Vec<GitHubRepository>>>> {
    let at_most = Duration::from_secs(at_most);
    gateway.repositories(device, at_most).await.map(Json)
}

#[derive(Deserialize)]
struct AtMost {
    #[serde(default = "a_minute")]
    at_most: u64,
}

fn a_minute() -> u64 {
    60
}

async fn pull_request(
    State(gateway): State<Gateway>,
    _: Caller,
    Path((owner, repository, number)): Path<(String, String, u64)>,
    Query(AtMost { at_most }): Query<AtMost>,
) -> Result<Json<Known<PrDetail>>> {
    let id = PrId::new(&format!("{owner}/{repository}"), number);
    let id = id.map_err(|error| Failure::from(error.to_string()))?;
    gateway
        .pr(&id, Duration::from_secs(at_most))
        .await
        .map(Json)
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: u64,
}

#[derive(Deserialize)]
struct InBrief {
    #[serde(default)]
    brief: bool,
    #[serde(default)]
    turns: Option<usize>,
}

#[derive(Deserialize)]
struct Before {
    #[serde(default)]
    before: Option<u64>,
    #[serde(default = "a_few")]
    limit: usize,
}

fn a_few() -> usize {
    20
}

async fn turns(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(thread): Path<ThreadId>,
    Query(Before { before, limit }): Query<Before>,
) -> Result<Json<TurnPage>> {
    let page = gateway.turns(device, thread, before, limit).await;
    page.map(Json)
}

async fn turn(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path((thread, at)): Path<(ThreadId, u64)>,
) -> Result<Json<Option<Turn>>> {
    gateway.turn(device, thread, at).await.map(Json)
}

async fn log(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path(thread): Path<ThreadId>,
    Query(After { after }): Query<After>,
    Query(Limit { limit }): Query<Limit>,
) -> Result<Json<Vec<Event>>> {
    gateway
        .events(device, thread, after, limit as usize, false)
        .await
        .map(Json)
}

async fn blob(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    Path((thread, blob)): Path<(ThreadId, BlobId)>,
) -> Result<Response> {
    let blob = gateway.blob(device, thread, blob).await?;
    Ok(kept_forever(&blob.mime, blob.bytes.0))
}

fn kept_forever(mime: &str, bytes: Vec<u8>) -> Response {
    let mut headers = HeaderMap::new();
    let mime = mime
        .parse()
        .unwrap_or(header::HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::CONTENT_TYPE, mime);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    let forever = header::HeaderValue::from_static("private, max-age=31536000, immutable");
    headers.insert(header::CACHE_CONTROL, forever);
    (headers, Body::from(bytes)).into_response()
}

async fn look_for_icons(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
) -> Result<Response> {
    gateway.look_for_icons(device)?;
    Ok(Json(()).into_response())
}

async fn icon(State(gateway): State<Gateway>, Path(sum): Path<String>) -> Result<Response> {
    Ok(kept_forever("image/png", gateway.icon(&sum)?))
}

struct Received(mpsc::Receiver<Sent>);

impl futures_core::Stream for Received {
    type Item = std::result::Result<Sent, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context).map(|sent| sent.map(Ok))
    }
}

fn sent(message: &impl Serialize) -> Sent {
    Sent::default().data(serde_json::to_string(message).expect("messages always serialize"))
}

fn stream(received: mpsc::Receiver<Sent>) -> Response {
    Sse::new(Received(received))
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
        .into_response()
}

fn release_of(headers: &HeaderMap) -> Option<Release> {
    let agent = headers.get(header::USER_AGENT)?.to_str().ok()?;
    agent.strip_prefix(USER_AGENT)?.parse().ok()
}

fn system_of(headers: &HeaderMap) -> String {
    let system = headers.get(SYSTEM).and_then(|system| system.to_str().ok());
    system.unwrap_or_default().to_owned()
}

async fn news(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    UntilRemoved(mut session): UntilRemoved,
    headers: HeaderMap,
) -> Response {
    let (out, received) = mpsc::channel(64);
    let open = gateway.app_opened(device, release_of(&headers), system_of(&headers));
    tokio::spawn(async move {
        let _open = open;
        let follow = async {
            loop {
                let (index, mut news) = gateway.news();
                if out
                    .send(sent(&News::All {
                        index: Box::new(index),
                    }))
                    .await
                    .is_err()
                {
                    return;
                }
                loop {
                    let news = tokio::select! {
                        news = news.recv() => news,
                        () = out.closed() => return,
                    };
                    match news {
                        Ok((to, _)) if to.is_some_and(|to| to != device) => {}
                        Ok((_, news)) if out.send(sent(&news)).await.is_err() => return,
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(_)) => break,
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
            }
        };
        tokio::select! {
            () = follow => {}
            _ = session.changed() => {}
        }
    });
    stream(received)
}

async fn events(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    UntilRemoved(mut session): UntilRemoved,
    Path(thread): Path<ThreadId>,
    Query(After { after }): Query<After>,
    Query(InBrief { brief, turns }): Query<InBrief>,
) -> Result<Response> {
    gateway.worker_of(thread)?;
    let (out, received) = mpsc::channel(64);
    let (news_out, mut news) = mpsc::channel(64);
    let asked_by = meh_telemetry::here();
    let asked = Asked {
        after,
        brief,
        turns,
    };
    tokio::spawn(async move {
        let send = async {
            while let Some(news) = news.recv().await {
                if out.send(sent(&news)).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            result = gateway.follow(device, thread, asked, news_out, asked_by) => {
                if let Err(error) = result {
                    tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "stopped following a thread");
                }
            }
            () = send => {}
            () = out.closed() => {}
            _ = session.changed() => {}
        }
    });
    Ok(stream(received))
}

async fn search(
    State(gateway): State<Gateway>,
    Caller(device): Caller,
    UntilRemoved(mut session): UntilRemoved,
    Query(search): Query<Search>,
) -> Response {
    let (out, received) = mpsc::channel(16);
    let mut answers = gateway.search(Some(device), &search);
    tokio::spawn(async move {
        let pass_on = async {
            while let Some(results) = answers.recv().await {
                if out.send(sent(&results)).await.is_err() {
                    return;
                }
            }
            let _ = out.send(sent(&Results::Done)).await;
        };
        tokio::select! {
            () = pass_on => {}
            () = out.closed() => {}
            _ = session.changed() => {}
        }
    });
    stream(received)
}

async fn terminal(
    State(gateway): State<Gateway>,
    UntilRemoved(mut session): UntilRemoved,
    Path(terminal): Path<String>,
) -> Response {
    let (out, received) = mpsc::channel(64);
    let mut output = gateway.terminal(&terminal);
    tokio::spawn(async move {
        loop {
            let bytes = tokio::select! {
                bytes = output.recv() => bytes,
                () = out.closed() => return,
                _ = session.changed() => return,
            };
            let Ok(bytes) = bytes else { return };
            if out.send(sent(&bytes)).await.is_err() {
                return;
            }
        }
    });
    stream(received)
}

async fn orders(
    State(gateway): State<Gateway>,
    Caller(worker): Caller,
    UntilRemoved(mut session): UntilRemoved,
) -> Response {
    let (out, received) = mpsc::channel(64);
    let (link, mut orders) = gateway.link(worker);
    tokio::spawn(async move {
        let follow = async {
            if out.send(sent(&Linked { link })).await.is_err() {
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
        }
        gateway.unlink(worker, link);
    });
    stream(received)
}

async fn reports(
    State(gateway): State<Gateway>,
    Caller(worker): Caller,
    body: Body,
) -> Result<Json<bool>> {
    #[derive(Deserialize)]
    struct Loose {
        link: u64,
        reports: Vec<Value>,
    }
    let Loose { link, reports } =
        serde_json::from_slice(&body).map_err(|e| Failure::from(e.to_string()))?;
    let known = |report| serde_json::from_value::<Report>(report).ok();
    let reports = reports.into_iter().filter_map(known).collect();
    gateway.report(worker, link, reports).map(Json)
}

pub async fn serve(gateway: Gateway, addresses: &[SocketAddr]) -> io::Result<Vec<SocketAddr>> {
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
    let strangers = Strangers::new(STRANGERS);
    let mut listening = vec![];
    for address in addresses {
        let encrypted = encrypt(
            ports::listen(*address)?,
            tls.clone(),
            Some(strangers.clone()),
        )?;
        listening.push(encrypted.address);
        let router = router(gateway.clone()).into_make_service_with_connect_info::<Guest>();
        tokio::spawn(async move { axum::serve(encrypted, router).await });
    }
    Ok(listening)
}

pub async fn drop_silent(gateway: Gateway) {
    loop {
        tokio::time::sleep(KEEP_ALIVE).await;
        gateway.drop_silent();
        gateway.give_up_on_restarts(crate::now_ms());
        gateway.look_at_ages(crate::now_ms());
    }
}

pub async fn renew_sign_ins(gateway: Gateway) {
    loop {
        gateway.renew_chatgpts().await;
        gateway.renew_sign_ins().await;
        gateway.renew_github().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DOCS: &str = include_str!("../../../../web/site/src/content/docs/docs/api.mdx");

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
