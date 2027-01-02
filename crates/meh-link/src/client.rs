use crate::{
    api::{
        DEFAULT_PORT, Endpoint, ErrorCode, Hidden, Moved, Problem,
        endpoint::{self, File, Live, Passed, Written},
        files::{ABOUT, About},
        gateway_migration::{BlockingThread, SendGateway},
        members::{
            Challenge, FinishPairing, GatewaySeen, Knock, Knocked, MakeChallenge, PairingFinished,
            PairingStarted, SeeGateway, SignIn, StartPairing, Token,
        },
        proof_of_key,
        tunnel::{self, ConnectToPort},
    },
    compression::{DeflateDecoder, ENCODING},
    copy::CHECK_ITS_THERE,
    keys::{DeviceKey, PublicKey, Purpose},
    listen::{MOST_ADDRESSES, for_others, is_itself},
    pairing::{Bytes, CODE_LIFETIME_MS, Code, Fingerprint, Introduction, Joining, PairError},
    receipt::Receipts,
    release::{BuildNumber, Version},
    shared::State,
    tls,
    tunnel::Tunnel,
};
use endpoint_pool::{ActiveEndpoint, EndpointPool};
use meh_proto::{compat_serde::lenient, id::DeviceId};
use reqwest::{
    Method, Response, StatusCode,
    header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    convert::Infallible,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Mutex, watch},
    time::timeout,
};
use tracing::{Instrument, Span, field::Empty};

mod backoff;
mod endpoint_pool;

pub use backoff::ReconnectBackoff;
pub use endpoint_pool::IN_FLIGHT_PER_STREAM;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paired {
    pub device: DeviceId,
    pub gateway: DeviceId,
    pub gateway_key: PublicKey,
    pub gateway_name: String,
    pub addresses: Vec<String>,
    pub certificate: Bytes,
}

impl Moved {
    pub fn paired(&self, device: DeviceId) -> Paired {
        Paired {
            device,
            gateway: self.gateway,
            gateway_key: self.key,
            gateway_name: self.name.clone(),
            addresses: self.addresses.clone(),
            certificate: self.certificate.clone(),
        }
    }
}

fn put_first(addresses: &mut Vec<String>, address: String) {
    addresses.retain(|known| *known != address);
    addresses.insert(0, address);
    addresses.truncate(MOST_ADDRESSES);
}

impl Paired {
    pub fn is_same_gateway(&self, other: &Self) -> bool {
        self.gateway == other.gateway && self.certificate == other.certificate
    }

    pub fn is_now_at(&mut self, address: String) {
        put_first(&mut self.addresses, address);
    }

    pub fn with(&self, moved: &Moved) -> Self {
        let mut new = moved.paired(self.device);
        let carried = self.addresses.iter();
        let carried = carried.filter(|address| is_itself(address));
        new.addresses.extend(carried.cloned());
        new
    }

    pub fn moved(&self) -> Moved {
        Moved {
            gateway: self.gateway,
            key: self.gateway_key,
            name: self.gateway_name.clone(),
            addresses: for_others(&self.addresses),
            certificate: self.certificate.clone(),
        }
    }
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum ClientError {
    #[error("can't reach the gateway at {address}. {CHECK_ITS_THERE}")]
    Unreachable { address: String },
    #[error("the connection to the gateway was lost")]
    Lost,
    #[error("the gateway at {address} isn't the one you paired with, so nothing was sent to it")]
    WrongGateway { address: String },
    #[error("{message}")]
    Refused { code: ErrorCode, message: String },
    #[error("{message}")]
    ThreadsRunning {
        code: ErrorCode,
        message: String,
        threads: Vec<BlockingThread>,
    },
    #[error("{0}")]
    GaveUp(String),
    #[error("{gateway} needs a newer mehd for this")]
    OlderGateway { gateway: String },
    #[error("this version of meh is too old for your gateway")]
    TooOld,
    #[error("{} is your gateway now", .0.name)]
    Moved(Box<Moved>),
    #[error(transparent)]
    Pairing(#[from] PairError),
    #[error("the gateway sent something this version can't read: {0}")]
    Unreadable(String),
    #[error("couldn't set up a secure connection: {0}")]
    Tls(String),
}

type Result<T> = std::result::Result<T, ClientError>;

impl ClientError {
    pub fn may_have_arrived(&self) -> bool {
        matches!(self, Self::Lost | Self::Unreadable(_))
    }

    pub fn is_no_answer(&self) -> bool {
        match self {
            Self::Unreachable { .. } | Self::Lost => true,
            Self::Refused { code, .. } | Self::ThreadsRunning { code, .. } => {
                matches!(
                    code,
                    ErrorCode::Moving | ErrorCode::Offline | ErrorCode::TooSlow | ErrorCode::Busy
                )
            }
            _ => false,
        }
    }

    pub fn blocked_by(&self) -> &[BlockingThread] {
        match self {
            Self::ThreadsRunning { threads, .. } => threads,
            _ => &[],
        }
    }
}

pub const USER_AGENT: &str = "meh/";
pub const SYSTEM: &str = "meh-system";
pub const BUILD: &str = "meh-build";
const CONNECT: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_secs(40);
const QUIET_STREAM: Duration = Duration::from_secs(45);
const SLOWEST_READ: Duration = Duration::from_secs(60);
const SLOWEST_WORK: Duration = Duration::from_secs(16 * 60);
const TUNNEL_OPENS_WITHIN: Duration = Duration::from_secs(30);
pub const TUNNEL_CONNECTION_WINDOW: u32 = 128 * IN_FLIGHT_PER_STREAM;
const SIGN_IN: Duration = Duration::from_secs(20);
const BIG: usize = 256 * 1024;
const KEEP_ALIVE: Duration = Duration::from_secs(15);
const TRIES_AGAIN: usize = 5;
const BETWEEN_TRIES: Duration = Duration::from_secs(1);

pub async fn can_reach(addresses: &[String]) -> bool {
    const REACH: Duration = Duration::from_secs(3);
    let mut tries = tokio::task::JoinSet::new();
    for address in addresses.iter().cloned() {
        tries.spawn(tokio::time::timeout(
            REACH,
            tokio::net::TcpStream::connect(address),
        ));
    }
    while let Some(tried) = tries.join_next().await {
        if matches!(tried, Ok(Ok(Ok(_)))) {
            return true;
        }
    }
    false
}

pub async fn see_gateway(address: &str) -> Result<GatewaySeen> {
    as_a_stranger(address, &SeeGateway {}).await
}

async fn as_a_stranger<E: Endpoint>(address: &str, asked: &E) -> Result<E::Answer> {
    let (tls, _) = tls::noting().map_err(|e| ClientError::Tls(e.to_string()))?;
    ask_as_a_stranger(&http(tls)?, address, asked).await
}

pub async fn hand_in(
    to: &Moved,
    Hidden(ticket): &Hidden,
    asked: &SendGateway,
    database: reqwest::Body,
) -> Result<()> {
    let expected = crate::shared::certificate(&to.certificate)
        .ok_or_else(|| ClientError::Tls("the gateway's certificate is damaged".to_owned()))?;
    let tls = tls::pinned(expected).map_err(|e| ClientError::Tls(e.to_string()))?;
    let http = patient(tls)?;
    let address = to.addresses.first().ok_or(ClientError::Lost)?;
    let Written { path, .. } = written(asked)?;
    let asks = Asks::for_one_of::<SendGateway>(&path);
    let request = http
        .request(asks.method.clone(), format!("https://{address}{path}"))
        .bearer_auth(ticket)
        .header("content-type", "application/octet-stream")
        .body(database);
    read(send(request, &asks, address).await?).await
}

fn http(tls: rustls::ClientConfig) -> Result<reqwest::Client> {
    built(builder(tls).read_timeout(SILENCE))
}

fn patient(tls: rustls::ClientConfig) -> Result<reqwest::Client> {
    built(builder(tls).tcp_keepalive(KEEP_ALIVE))
}

fn for_tunnels(mut tls: rustls::ClientConfig) -> Result<reqwest::Client> {
    tls.alpn_protocols = vec![b"h2".to_vec()];
    built(
        endpoint_pool::keeps_alive(builder(tls))
            .http2_initial_connection_window_size(TUNNEL_CONNECTION_WINDOW),
    )
}

fn built(client: reqwest::ClientBuilder) -> Result<reqwest::Client> {
    client.build().map_err(|e| ClientError::Tls(e.to_string()))
}

fn builder(tls: rustls::ClientConfig) -> reqwest::ClientBuilder {
    let system = HeaderValue::from_static(std::env::consts::OS);
    let build = HeaderValue::from(BuildNumber::own().get());
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .user_agent(format!("{USER_AGENT}{}", Version::own()))
        .default_headers(
            [
                (HeaderName::from_static(SYSTEM), system),
                (HeaderName::from_static(BUILD), build),
            ]
            .into_iter()
            .collect(),
        )
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT)
}

fn failed(error: &reqwest::Error, address: &str) -> ClientError {
    let address = address.to_owned();
    if refused_certificate(error) {
        return ClientError::WrongGateway { address };
    }
    if error.is_connect() {
        return ClientError::Unreachable { address };
    }
    ClientError::Lost
}

fn refused_certificate(error: &(dyn std::error::Error + 'static)) -> bool {
    use rustls::{CertificateError::ApplicationVerificationFailure, Error::InvalidCertificate};
    let wrapped = error
        .downcast_ref::<std::io::Error>()
        .and_then(|e| e.get_ref());
    matches!(
        error.downcast_ref(),
        Some(InvalidCertificate(ApplicationVerificationFailure))
    ) || wrapped.is_some_and(|inner| refused_certificate(inner))
        || error.source().is_some_and(refused_certificate)
}

struct Answer {
    response: Response,
    span: Span,
}

fn unsqueezes(response: &Response) -> Option<DeflateDecoder> {
    let said = response.headers().get(CONTENT_ENCODING)?;
    (said == ENCODING).then(DeflateDecoder::default)
}

impl Answer {
    async fn body(self) -> Result<Vec<u8>> {
        let Self { response, span } = self;
        let unsqueezes = unsqueezes(&response);
        let body = response.bytes().await.map_err(|_| {
            meh_telemetry::failed(&span, "_OTHER");
            ClientError::Lost
        })?;
        span.record("http.response.body.size", body.len());
        match unsqueezes {
            Some(mut its) => its.more(&body).map_err(unreadable),
            None => Ok(body.to_vec()),
        }
    }
}

fn unreadable(error: impl std::fmt::Display) -> ClientError {
    ClientError::Unreadable(error.to_string())
}

async fn read<T: DeserializeOwned>(answer: Answer) -> Result<T> {
    let body = check(answer).await?.body().await?;
    let body = match body.as_slice() {
        [] => b"null",
        body => body,
    };
    lenient(|| serde_json::from_slice(body)).map_err(unreadable)
}

async fn check(answer: Answer) -> Result<Answer> {
    let status = answer.response.status();
    if status.is_success() {
        return Ok(answer);
    }
    let body = answer.body().await.unwrap_or_default();
    Err(refusal(status, &body))
}

fn mime_of(answer: &Answer) -> String {
    let said = answer.response.headers().get(CONTENT_TYPE);
    let said = said.and_then(|said| said.to_str().ok());
    said.unwrap_or("application/octet-stream").to_owned()
}

fn refusal(status: StatusCode, body: &[u8]) -> ClientError {
    let problem = serde_json::from_slice(body).unwrap_or_else(|_| Problem {
        error: format!("the gateway answered {status}"),
        code: None,
        moved: None,
        blocked_by: vec![],
    });
    let code = problem.code;
    let code = code.unwrap_or_else(|| ErrorCode::of_status(status.as_u16()));
    match (problem.moved, code) {
        (Some(moved), _) => ClientError::Moved(moved),
        (None, ErrorCode::TooOld) => ClientError::TooOld,
        (None, code) if !problem.blocked_by.is_empty() => ClientError::ThreadsRunning {
            code,
            message: problem.error,
            threads: problem.blocked_by,
        },
        (None, code) => ClientError::Refused {
            code,
            message: problem.error,
        },
    }
}

struct Asks<'a> {
    method: Method,
    path: &'a str,
    route: String,
    does: Option<&'a str>,
    may_be_squeezed: bool,
    is_safe_twice: bool,
}

impl<'a> Asks<'a> {
    fn new(method: Method, path: &'a str) -> Self {
        let route = template(path);
        Self {
            is_safe_twice: method.is_idempotent(),
            method,
            path,
            route,
            does: None,
            may_be_squeezed: true,
        }
    }

    fn to_hand_on(method: Method, path: &'a str) -> Self {
        Self {
            may_be_squeezed: false,
            ..Self::new(method, path)
        }
    }

    fn for_one_of<E: Endpoint>(path: &'a str) -> Self {
        Self {
            method: E::METHOD,
            path,
            route: E::PATH.to_owned(),
            does: Some(E::NAME),
            may_be_squeezed: true,
            is_safe_twice: E::METHOD.is_idempotent(),
        }
    }
}

async fn send(request: reqwest::RequestBuilder, asks: &Asks<'_>, address: &str) -> Result<Answer> {
    let Asks {
        method,
        route,
        does,
        ..
    } = asks;
    let (host, port) = address.rsplit_once(':').unwrap_or((address, ""));
    let span = tracing::info_span!(
        "http.client",
        sentry.op = "http.client",
        sentry.name = format!("{method} {route}"),
        otel.kind = "client",
        otel.status_code = Empty,
        "error.type" = Empty,
        http.request.method = method.as_str(),
        http.response.status_code = Empty,
        http.response.body.size = Empty,
        rpc.method = does,
        server.address = host,
        server.port = port.parse::<u16>().ok(),
        url.template = route,
        meh.gateway_ms = Empty,
    );
    let send = async {
        let request = match meh_telemetry::here() {
            Some(traceparent) => request.header("traceparent", traceparent),
            None => request,
        };
        request.send().await
    };
    let result = send.instrument(span.clone()).await;
    match &result {
        Ok(response) => {
            let status = response.status();
            span.record("http.response.status_code", status.as_u16());
            span.record("meh.gateway_ms", gateway_took(response.headers()));
            if status.is_client_error() || status.is_server_error() {
                meh_telemetry::failed(&span, status.as_str());
            }
        }
        Err(error) if error.is_connect() => meh_telemetry::failed(&span, "connection_error"),
        Err(error) if error.is_timeout() => meh_telemetry::failed(&span, "timeout"),
        Err(_) => meh_telemetry::failed(&span, "_OTHER"),
    }
    let response = result.map_err(|error| failed(&error, address))?;
    Ok(Answer { response, span })
}

fn gateway_took(headers: &HeaderMap) -> Option<f64> {
    let timing = headers.get("server-timing")?.to_str().ok()?;
    timing.strip_prefix("meh;dur=")?.parse().ok()
}

fn template(path: &str) -> String {
    let path = path.split('?').next().unwrap_or_default();
    let mut out = String::new();
    let mut above = "";
    for part in path.split('/').skip(1) {
        out.push('/');
        match above {
            "skills" | "builds" => out.push_str("{sum}"),
            "screens" | "streams" => out.push_str("{to}"),
            "git" => out.push_str("{owner}"),
            _ if out.ends_with("/git/{owner}/") => out.push_str("{repository}"),
            _ => out.push_str(part),
        }
        above = part;
    }
    out
}

async fn ask_as_a_stranger<E: Endpoint>(
    http: &reqwest::Client,
    address: &str,
    asked: &E,
) -> Result<E::Answer> {
    let Written { path, body } = written(asked)?;
    let asks = Asks::for_one_of::<E>(&path);
    let request = http
        .request(asks.method.clone(), format!("https://{address}{path}"))
        .header("content-type", "application/json")
        .body(body.unwrap_or_default());
    read(send(request, &asks, address).await?).await
}

fn written<E: Endpoint>(asked: &E) -> Result<Written> {
    endpoint::write(asked).map_err(|message| {
        let code = ErrorCode::Unreadable;
        ClientError::Refused { code, message }
    })
}

pub fn read_address(text: &str) -> String {
    let text = text.split_once('#').map_or(text, |(address, _)| address);
    let text = text
        .trim()
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let has_port = match text.rsplit_once(':') {
        Some((host, port)) => {
            port.parse::<u16>().is_ok() && (!host.contains(':') || host.ends_with(']'))
        }
        None => false,
    };
    match text.parse::<std::net::Ipv6Addr>() {
        Ok(address) => format!("[{address}]:{DEFAULT_PORT}"),
        Err(_) if has_port => text.to_owned(),
        Err(_) => format!("{text}:{DEFAULT_PORT}"),
    }
}

pub fn invitation(addresses: &[String], code: &str) -> String {
    let ways = for_others(addresses);
    let mut ways = ways.into_iter();
    let first = ways.next().unwrap_or_default();
    let others: String = ways.map(|address| format!(",{address}")).collect();
    format!("https://{first}/#{code}{others}")
}

pub const PHONE_LINK: &str = "meh://pair/";

pub fn phone_invitation(addresses: &[String], code: &str) -> String {
    invitation(addresses, code).replacen("https://", PHONE_LINK, 1)
}

pub fn read_invitation(text: &str) -> Option<(Vec<String>, Option<Code>)> {
    let text = text.replace(PHONE_LINK, "https://");
    let words = || text.split_whitespace();
    let is_code = |word: &&str| word.parse::<Code>().is_ok() && *word == word.to_uppercase();
    let link = words()
        .find(|word| word.starts_with("https://"))
        .or_else(|| words().find(|word| word.contains(['.', ':'])))
        .or_else(|| words().find(|word| !is_code(word)))?;
    let mut inside = link.split_once('#').map_or("", |(_, more)| more).split(',');
    let code = inside.next().and_then(|code| code.parse().ok());
    let beside = || words().find(is_code).and_then(|word| word.parse().ok());
    let others = inside.filter(|other| !other.is_empty()).map(read_address);
    let addresses = std::iter::once(read_address(link)).chain(others).collect();
    Some((addresses, code.or_else(beside)))
}

pub async fn pair(
    address: &str,
    code: &Code,
    introduction: Introduction,
) -> Result<(Paired, Option<String>)> {
    pair_machine(address, code, false, introduction, None).await
}

pub async fn pair_machine(
    address: &str,
    code: &Code,
    own_code: bool,
    introduction: Introduction,
    machine: Option<String>,
) -> Result<(Paired, Option<String>)> {
    let (tls, seen) = tls::noting().map_err(|e| ClientError::Tls(e.to_string()))?;
    let http = http(tls)?;
    let (joining, message) = Joining::start(code);
    let start = StartPairing { message, own_code };
    let started: PairingStarted = ask_as_a_stranger(&http, address, &start).await?;
    let seen: Fingerprint = *seen.get().ok_or(ClientError::Lost)?;
    let (proving, confirmation) = joining.prove(&started.message, seen, &introduction)?;
    let device = introduction.id;
    let finish = FinishPairing {
        pairing: started.pairing,
        introduction,
        confirmation,
        machine,
    };
    let finished: PairingFinished = ask_as_a_stranger(&http, address, &finish).await?;
    proving.check(&finished.welcome, &finished.confirmation)?;
    let welcome = finished.welcome;
    let paired = Paired {
        device,
        gateway: welcome.gateway,
        gateway_key: welcome.key,
        gateway_name: welcome.name,
        addresses: vec![address.to_owned()],
        certificate: Bytes(seen.to_vec()),
    };
    Ok((paired, welcome.you_are))
}

pub async fn pair_once_let_in(
    address: &str,
    code: &Code,
    introduction: Introduction,
    machine: Option<String>,
    heard: watch::Sender<Option<bool>>,
) -> Result<(Paired, Option<String>)> {
    let knock = Knock {
        device: introduction.id,
        name: introduction.name.clone(),
    };
    tokio::select! {
        paired = keep_pairing(address, code, introduction, machine) => paired,
        never = keep_knocking(address, knock, heard) => match never {},
    }
}

const ASKS_EVERY: Duration = Duration::from_secs(2);

async fn keep_pairing(
    address: &str,
    code: &Code,
    introduction: Introduction,
    machine: Option<String>,
) -> Result<(Paired, Option<String>)> {
    let until = Instant::now() + Duration::from_millis(CODE_LIFETIME_MS);
    loop {
        let (introduction, machine) = (introduction.clone(), machine.clone());
        match pair_machine(address, code, true, introduction, machine).await {
            Err(ClientError::Refused {
                code: ErrorCode::WrongCode | ErrorCode::CodeOver,
                ..
            }) if Instant::now() < until => tokio::time::sleep(ASKS_EVERY).await,
            done => return done,
        }
    }
}

async fn keep_knocking(
    address: &str,
    knock: Knock,
    heard: watch::Sender<Option<bool>>,
) -> Infallible {
    loop {
        match as_a_stranger(address, &knock).await {
            Ok(Knocked::Heard) => drop(heard.send_replace(Some(true))),
            Ok(Knocked::TurnedAway | Knocked::Unknown) | Err(ClientError::Refused { .. }) => {
                heard.send_replace(Some(false));
            }
            Err(_) => {}
        }
        tokio::time::sleep(ASKS_EVERY).await;
    }
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    paired: Paired,
    ways: EndpointPool,
    key: DeviceKey,
    patient: reqwest::Client,
    tunnels: reqwest::Client,
    token: Mutex<Option<(String, Instant)>>,
}

impl Client {
    pub fn new(paired: Paired, key: DeviceKey) -> Result<Self> {
        let expected = crate::shared::certificate(&paired.certificate)
            .ok_or_else(|| ClientError::Tls("the saved certificate is damaged".to_owned()))?;
        let tls = tls::pinned(expected).map_err(|e| ClientError::Tls(e.to_string()))?;
        let token = Mutex::default();
        Ok(Self(Arc::new(Inner {
            patient: patient(tls.clone())?,
            tunnels: for_tunnels(tls.clone())?,
            ways: EndpointPool::new(tls, paired.addresses.clone()),
            paired,
            key,
            token,
        })))
    }

    pub fn paired(&self) -> &Paired {
        &self.0.paired
    }

    pub fn addresses(&self) -> Vec<String> {
        self.0.ways.addresses()
    }

    pub async fn look_again(&self) {
        self.0.ways.look_again().await;
    }

    pub async fn reachable_address(&self) -> Result<String> {
        Ok(self.0.ways.get().await?.address.clone())
    }

    pub async fn find_at(&self, typed: &str) -> Result<()> {
        self.0.ways.find_at(read_address(typed)).await
    }

    pub fn hints(&self) -> watch::Receiver<u64> {
        self.0.ways.hints()
    }

    pub fn live(&self) -> watch::Receiver<u64> {
        self.0.ways.live()
    }

    pub fn learn(&self, state: &State) -> Option<Vec<String>> {
        let gateway = state
            .devices
            .get(&self.0.paired.gateway)?
            .gateway
            .as_ref()?;
        self.0.ways.are_on_a_vpn(&gateway.on_a_vpn);
        self.0.ways.change_addresses(|held| {
            let all = merge(held, &gateway.addresses)?;
            held.clone_from(&all);
            Some(all)
        })
    }

    pub fn key(&self) -> &DeviceKey {
        &self.0.key
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let asks = Asks::new(Method::GET, path);
        read(self.request(&asks, None).await?.0).await
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let body = serde_json::to_vec(body).expect("requests always serialize");
        let asks = Asks::new(Method::POST, path);
        read(self.request(&asks, Some(body)).await?.0).await
    }

    async fn asks<E: Endpoint>(&self, asked: &E) -> Result<(Answer, Arc<ActiveEndpoint>)> {
        self.asks_as(asked, E::METHOD.is_idempotent()).await
    }

    async fn asks_as<E: Endpoint>(
        &self,
        asked: &E,
        is_safe_twice: bool,
    ) -> Result<(Answer, Arc<ActiveEndpoint>)> {
        let Written { path, body } = written(asked)?;
        if body.as_ref().is_some_and(|body| body.len() > E::MOST) {
            return Err(ClientError::Refused {
                code: ErrorCode::TooLarge,
                message: format!("Maximum size is {} KB", E::MOST / 1024),
            });
        }
        let asks = Asks {
            is_safe_twice,
            ..Asks::for_one_of::<E>(&path)
        };
        self.request(&asks, body).await
    }

    pub async fn file<E: Endpoint<Answer = File>>(&self, asked: E) -> Result<File> {
        let answer = check(self.asks(&asked).await?.0).await?;
        let mime = mime_of(&answer);
        let bytes = Bytes(answer.body().await?);
        Ok(File { mime, bytes })
    }

    pub async fn ask<E: Endpoint>(&self, asked: E) -> Result<E::Answer> {
        read(self.asks(&asked).await?.0).await
    }

    pub async fn ask_once<E: Endpoint>(&self, asked: E) -> Result<E::Answer> {
        read(self.asks_as(&asked, false).await?.0).await
    }

    pub async fn upload<E: Endpoint>(
        &self,
        asked: &E,
        make_body: impl Fn() -> Result<reqwest::Body>,
    ) -> Result<E::Answer> {
        const {
            assert!(E::SENDS_A_FILE, "upload is for file-streaming endpoints");
        }
        const LONGEST_UPLOAD: Duration = Duration::from_secs(30 * 60);
        let Written { path, .. } = written(asked)?;
        let asks = Asks::for_one_of::<E>(&path);
        let mut tried_again = false;
        loop {
            let way = self.0.ways.get().await?;
            let address = &way.address;
            let attempt = async {
                let mut fresh = false;
                loop {
                    let token = self.token(&way, fresh).await?;
                    let body = make_body()?;
                    let request = self
                        .0
                        .patient
                        .request(asks.method.clone(), format!("https://{address}{path}"))
                        .bearer_auth(token)
                        .header("content-type", "application/octet-stream")
                        .body(body);
                    let answer = send(request, &asks, address).await?;
                    if answer.response.status() != StatusCode::UNAUTHORIZED || fresh {
                        return read(answer).await;
                    }
                    fresh = true;
                }
            };
            let result = match timeout(LONGEST_UPLOAD, attempt).await {
                Ok(result) => result,
                Err(_) => Err(ClientError::Lost),
            };
            match result {
                Ok(answer) => return Ok(answer),
                Err(error @ (ClientError::Unreachable { .. } | ClientError::Lost))
                    if !tried_again =>
                {
                    self.0.ways.lost(&way);
                    tried_again = true;
                    let _ = error;
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub async fn ask_again<E: Endpoint + Clone>(&self, asked: &E) -> Result<E::Answer> {
        for _ in 0..TRIES_AGAIN {
            match self.ask(asked.clone()).await {
                Err(error) if error.is_no_answer() => tokio::time::sleep(BETWEEN_TRIES).await,
                answer => return answer,
            }
        }
        self.ask(asked.clone()).await
    }

    pub async fn bytes(&self, path: &str) -> Result<Vec<u8>> {
        let answer = check(self.request(&Asks::new(Method::GET, path), None).await?.0).await?;
        answer.body().await
    }

    pub async fn carry(
        &self,
        method: Method,
        path: &str,
        headers: HeaderMap,
        body: reqwest::Body,
    ) -> Result<Response> {
        let way = self.0.ways.get().await?;
        let http = &self.0.patient;
        self.carry_through(http, &way, method, path, headers, body)
            .await
    }

    pub async fn carry_live(&self, path: &str, body: reqwest::Body) -> Result<Response> {
        let way = self.0.ways.get().await?;
        let (method, headers) = (Method::POST, HeaderMap::new());
        self.carry_through(&way.http, &way, method, path, headers, body)
            .await
    }

    async fn carry_through(
        &self,
        http: &reqwest::Client,
        way: &ActiveEndpoint,
        method: Method,
        path: &str,
        headers: HeaderMap,
        body: reqwest::Body,
    ) -> Result<Response> {
        let address = &way.address;
        let token = self.token(way, false).await?;
        let url = format!("https://{address}{path}");
        let request = http.request(method.clone(), url);
        let request = request.headers(headers).bearer_auth(token).body(body);
        let answer = send(request, &Asks::to_hand_on(method, path), address).await?;
        Ok(answer.response)
    }

    pub async fn connect(&self, asked: ConnectToPort) -> Result<Tunnel> {
        self.opens_tunnel(&written(&asked)?.path, ConnectToPort::PATH)
            .await
    }

    pub async fn join_tunnel(&self, to: &str) -> Result<Tunnel> {
        self.opens_tunnel(&tunnel::worker_path(to), tunnel::WORKER_PATH)
            .await
    }

    async fn opens_tunnel(&self, path: &str, route: &str) -> Result<Tunnel> {
        let opens = async {
            let (mut is_fresh, mut tried_again) = (false, false);
            loop {
                let way = self.0.ways.get().await?;
                match self.opens_tunnel_with(&way, (path, route), is_fresh).await {
                    Err(ClientError::Refused {
                        code: ErrorCode::SignedOut,
                        ..
                    }) if !is_fresh => is_fresh = true,
                    Err(ClientError::Unreachable { .. } | ClientError::Lost) if !tried_again => {
                        self.look_again().await;
                        tried_again = true;
                    }
                    opened => return opened,
                }
            }
        };
        timeout(TUNNEL_OPENS_WITHIN, opens)
            .await
            .unwrap_or(Err(ClientError::Lost))
    }

    async fn opens_tunnel_with(
        &self,
        way: &ActiveEndpoint,
        (path, route): (&str, &str),
        fresh: bool,
    ) -> Result<Tunnel> {
        let address = &way.address;
        let token = self.token(way, fresh).await?;
        let (begun, outgoing) = Tunnel::begin();
        let request = self.0.tunnels.post(format!("https://{address}{path}"));
        let request = request
            .bearer_auth(token)
            .body(reqwest::Body::wrap_stream(outgoing));
        let asks = Asks {
            route: route.to_owned(),
            ..Asks::to_hand_on(Method::POST, path)
        };
        let answer = check(send(request, &asks, address).await?).await?;
        Ok(begun.open(answer.response.bytes_stream()))
    }

    pub async fn download(&self, path: &str) -> Result<Response> {
        let way = self.0.ways.get().await?;
        let asks = Asks::to_hand_on(Method::GET, path);
        let begins = async {
            let sent = self.request_through(&self.0.patient, &way, &asks, None);
            check(sent.await?).await
        };
        let answer = timeout(SLOWEST_READ, begins).await;
        Ok(answer.map_err(|_| ClientError::Lost)??.response)
    }

    pub async fn passed<E: Endpoint<Answer = Passed>>(&self, asked: &E) -> Result<Coming> {
        self.coming(&written(asked)?.path).await
    }

    pub async fn coming(&self, path: &str) -> Result<Coming> {
        let response = self.download(path).await?;
        let about = response.headers().get(ABOUT);
        let about = about.and_then(|its| About::of_a_header(its.to_str().ok()?));
        let about = about
            .or_else(|| whole_from_an_older_one(&response))
            .ok_or_else(|| {
                ClientError::Unreadable("it doesn't say which file this is".to_owned())
            })?;
        Ok(Coming { about, response })
    }

    pub async fn message(&self, path: &str, body: Vec<u8>) -> Result<Response> {
        let asks = Asks::to_hand_on(Method::POST, path);
        let (answer, _) = self.request(&asks, Some(body)).await?;
        Ok(check(answer).await?.response)
    }

    pub async fn stream<T: DeserializeOwned>(&self, path: &str) -> Result<Stream<T>> {
        self.streams(self.request(&Asks::new(Method::GET, path), None).await?)
            .await
    }

    pub async fn follow<E, T>(&self, asked: E) -> Result<Stream<T>>
    where
        E: Endpoint<Answer = Live<T>>,
        T: DeserializeOwned,
    {
        self.streams(self.asks(&asked).await?).await
    }

    async fn streams<T>(&self, (answer, way): (Answer, Arc<ActiveEndpoint>)) -> Result<Stream<T>> {
        let response = check(answer).await?.response;
        Ok(Stream {
            unsqueezes: unsqueezes(&response),
            response,
            live: self.live(),
            client: self.clone(),
            way,
            received: 0,
            buffer: vec![],
            searched: 0,
            message: std::marker::PhantomData,
        })
    }

    async fn request(
        &self,
        asks: &Asks<'_>,
        body: Option<Vec<u8>>,
    ) -> Result<(Answer, Arc<ActiveEndpoint>)> {
        let slowest = match asks.method == Method::GET {
            true => SLOWEST_READ,
            false => SLOWEST_WORK,
        };
        let mut before = None;
        loop {
            let way = match self.0.ways.get().await {
                Ok(way) => way,
                Err(error) => {
                    tracing::debug!(
                        url.template = asks.route,
                        rpc.method = asks.does,
                        "no way to the gateway"
                    );
                    return Err(before.unwrap_or(error));
                }
            };
            let asked = self.request_on(&way, asks, body.as_deref());
            let error = match timeout(slowest, asked).await {
                Ok(Ok(answer)) => return Ok((answer, way)),
                Ok(Err(error)) => error,
                Err(_) => return Err(ClientError::Lost),
            };
            let wasnt_sent = match error {
                ClientError::Unreachable { .. } => true,
                ClientError::Lost => false,
                error => return Err(error),
            };
            self.0.ways.lost(&way);
            let may_have_arrived = !wasnt_sent || matches!(before, Some(ClientError::Lost));
            if before.is_some() || !(wasnt_sent || asks.is_safe_twice) {
                return Err(match may_have_arrived {
                    true => ClientError::Lost,
                    false => error,
                });
            }
            before = may_have_arrived
                .then_some(ClientError::Lost)
                .or(Some(error));
        }
    }

    async fn request_on(
        &self,
        way: &ActiveEndpoint,
        asks: &Asks<'_>,
        body: Option<&[u8]>,
    ) -> Result<Answer> {
        let is_big = body.is_some_and(|body| body.len() > BIG);
        let http = match is_big {
            true => &self.0.patient,
            false => &way.http,
        };
        self.request_through(http, way, asks, body).await
    }

    async fn request_through(
        &self,
        http: &reqwest::Client,
        way: &ActiveEndpoint,
        asks: &Asks<'_>,
        body: Option<&[u8]>,
    ) -> Result<Answer> {
        let Asks { method, path, .. } = asks;
        let address = &way.address;
        let mut fresh = false;
        loop {
            let token = self.token(way, fresh).await?;
            let mut request = http
                .request(method.clone(), format!("https://{address}{path}"))
                .bearer_auth(token);
            if asks.may_be_squeezed {
                request = request.header(ACCEPT_ENCODING, ENCODING);
            }
            if let Some(body) = body {
                request = request
                    .header("content-type", "application/json")
                    .body(body.to_vec());
            }
            let answer = send(request, asks, address).await?;
            if answer.response.status() != StatusCode::UNAUTHORIZED || fresh {
                return Ok(answer);
            }
            fresh = true;
        }
    }

    async fn token(&self, way: &ActiveEndpoint, fresh: bool) -> Result<String> {
        let mut held = self.0.token.lock().await;
        if let Some((token, until)) = held.as_ref().filter(|_| !fresh)
            && *until > Instant::now()
        {
            return Ok(token.clone());
        }
        let wasnt_sent = || ClientError::Unreachable {
            address: way.address.clone(),
        };
        let token = match timeout(SIGN_IN, self.sign_in(way)).await {
            Ok(Err(ClientError::Lost)) | Err(_) => return Err(wasnt_sent()),
            Ok(token) => token?,
        };
        let life = Duration::from_millis(token.expires_in_ms).mul_f32(0.8);
        let Hidden(token) = token.token;
        *held = Some((token.clone(), Instant::now() + life));
        Ok(token)
    }

    async fn sign_in(&self, way: &ActiveEndpoint) -> Result<Token> {
        let ActiveEndpoint { http, address, .. } = way;
        let key = &self.0.key;
        let receipts = match key.file() {
            Some(file) => Some(Receipts::beside(file, key.public()).await),
            None => None,
        };
        let made = ask_as_a_stranger(http, address, &MakeChallenge {}).await?;
        let Challenge { challenge } = made;
        let proof = proof_of_key(self.0.paired.gateway, &challenge);
        let signature = Bytes(key.sign(Purpose::SignIn, &proof));
        let sign_in = SignIn {
            device: self.0.paired.device,
            challenge,
            signature,
            receipt: receipts.as_ref().map(|its| Hidden(its.last())),
        };
        let mut token: Token = ask_as_a_stranger(http, address, &sign_in).await?;
        if let (Some(receipts), Some(Hidden(new))) = (receipts, token.receipt.take()) {
            receipts.keep(new);
        }
        Ok(token)
    }
}

fn whole_from_an_older_one(response: &Response) -> Option<About> {
    let mime = response.headers().get(CONTENT_TYPE)?.to_str().ok()?;
    Some(About {
        name: String::new(),
        mime: mime.to_owned(),
        size: response.content_length()?,
        mark: String::new(),
        from: 0,
        len: None,
        is_original: false,
    })
}

#[derive(Debug)]
pub struct Coming {
    pub about: About,
    response: Response,
}

impl Coming {
    pub fn into_response(self) -> Response {
        self.response
    }

    pub async fn more(&mut self) -> Result<Option<Vec<u8>>> {
        let more = timeout(SILENCE, self.response.chunk()).await;
        let more = more.map_err(|_| ClientError::Lost)?;
        let more = more.map_err(|_| ClientError::Lost)?;
        Ok(more.map(Into::into))
    }
}

pub struct Stream<T> {
    response: Response,
    unsqueezes: Option<DeflateDecoder>,
    live: watch::Receiver<u64>,
    client: Client,
    way: Arc<ActiveEndpoint>,
    received: u64,
    buffer: Vec<u8>,
    searched: usize,
    message: std::marker::PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned> Stream<T> {
    pub fn received(&self) -> u64 {
        self.received
    }

    pub async fn next(&mut self) -> Result<T> {
        let message = self.next_message().await?;
        self.read(&message)
    }

    pub fn read(&self, message: &[u8]) -> Result<T> {
        let read = lenient(|| serde_json::from_slice(message));
        read.map_err(unreadable)
    }

    pub async fn next_message(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(message) = take_message(&mut self.buffer, &mut self.searched) {
                return Ok(message);
            }
            let number = self.way.number;
            let chunk = tokio::select! {
                chunk = timeout(QUIET_STREAM, self.response.chunk()) => chunk,
                _ = self.live.wait_for(|live| *live != number) => return Err(ClientError::Lost),
            };
            match chunk {
                Ok(Ok(Some(chunk))) => {
                    self.received += chunk.len() as u64;
                    match &mut self.unsqueezes {
                        Some(its) => {
                            let more = its.more(&chunk).map_err(|_| ClientError::Lost)?;
                            self.buffer.extend(more);
                        }
                        None => self.buffer.extend_from_slice(&chunk),
                    }
                }
                Ok(Ok(None)) | Err(_) => return Err(ClientError::Lost),
                Ok(Err(_)) => {
                    self.client.0.ways.lost(&self.way);
                    return Err(ClientError::Lost);
                }
            }
        }
    }
}

fn take_message(buffer: &mut Vec<u8>, searched: &mut usize) -> Option<Vec<u8>> {
    loop {
        let from = searched.saturating_sub(1);
        let mut rest = buffer[from..].windows(2);
        let Some(end) = rest.position(|pair| pair == b"\n\n") else {
            *searched = buffer.len();
            return None;
        };
        *searched = 0;
        let block: Vec<u8> = buffer.drain(..from + end + 2).collect();
        let data = block
            .split(|&b| b == b'\n')
            .filter_map(|line| line.strip_prefix(b"data:"))
            .map(|line| line.strip_prefix(b" ").unwrap_or(line))
            .collect::<Vec<_>>();
        if !data.is_empty() {
            return Some(data.join(&b'\n'));
        }
    }
}

fn merge(held: &[String], told: &[String]) -> Option<Vec<String>> {
    if told.iter().all(|address| held.contains(address)) {
        return None;
    }
    let mut all: Vec<String> = vec![];
    for address in held.iter().take(1).chain(told).chain(held) {
        if !all.contains(address) {
            all.push(address.clone());
        }
    }
    all.truncate(MOST_ADDRESSES);
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_gateway_says_went_wrong_goes_before_its_status() {
        let said = |status: u16, body: &str| {
            let status = StatusCode::from_u16(status).unwrap();
            match refusal(status, body.as_bytes()) {
                ClientError::Refused { code, message } => (code, message),
                ClientError::ThreadsRunning { code, message, .. } => (code, message),
                other => panic!("{other}"),
            }
        };
        let no = "no".to_owned();
        let newer = r#"{"error": "no", "code": "no_thread"}"#;
        assert_eq!(said(404, newer), (ErrorCode::NoThread, no.clone()));
        let newest = r#"{"error": "no", "code": "on_fire"}"#;
        assert_eq!(said(503, newest), (ErrorCode::Failed, no));
        let (code, words) = said(404, "");
        assert_eq!(code, ErrorCode::UnknownRequest);
        assert!(words.starts_with("the gateway answered 404"), "{words}");
        let too_old = refusal(StatusCode::UPGRADE_REQUIRED, b"");
        assert!(matches!(too_old, ClientError::TooOld), "{too_old:?}");
    }

    #[test]
    fn a_route_never_says_which_one_it_was() {
        for (path, route) in [
            ("/link/git/acme/api", "/link/git/{owner}/{repository}"),
            ("/link/skills/6f96dca9", "/link/skills/{sum}"),
            ("/link/streams/6f96dca9", "/link/streams/{to}"),
            ("/link/orders?as=1", "/link/orders"),
        ] {
            assert_eq!(template(path), route);
        }
    }

    #[test]
    fn a_gateway_that_moved_is_looked_for_where_it_says_first() {
        let all = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let held = all(&["here:1", "cafe:1", "home:1"]);
        assert_eq!(merge(&held, &all(&["home:1", "here:1"])), None);
        assert_eq!(
            merge(&held, &all(&["office:1", "home:1"])),
            Some(all(&["here:1", "office:1", "home:1", "cafe:1"]))
        );
        let many: Vec<_> = (0..20).map(|n| format!("net{n}:1")).collect();
        let kept = merge(&held, &many).unwrap();
        assert_eq!(
            (kept.len(), kept[0].as_str(), kept[1].as_str()),
            (8, "here:1", "net0:1")
        );
    }

    #[test]
    fn addresses_can_be_written_the_way_people_write_them() {
        for (typed, read) in [
            ("192.168.1.24", "192.168.1.24:7433"),
            (" https://atlas:7000/ ", "atlas:7000"),
            ("atlas.tail.ts.net", "atlas.tail.ts.net:7433"),
            ("fd7a::1", "[fd7a::1]:7433"),
            ("[fd7a::1]:80", "[fd7a::1]:80"),
        ] {
            assert_eq!(read_address(typed), read);
        }
    }

    #[test]
    fn a_link_is_found_in_whatever_was_pasted() {
        let read = |text: &str| {
            let (mut addresses, code) = read_invitation(text)?;
            assert_eq!(addresses.len(), 1);
            Some((
                addresses.remove(0),
                code.map(|code| code.reveal().to_owned()),
            ))
        };
        let both = Some(("10.0.0.2:7433".to_owned(), Some("K7Q4M2".to_owned())));
        let link = invitation(&["10.0.0.2:7433".into()], "K7Q4M2");
        for text in [
            link.clone(),
            format!(
                "{link}\n\nPaste that link into meh on another device.\nmeh join 10.0.0.2:7433"
            ),
            "https://10.0.0.2:7433 K7Q4M2".into(),
            "K7Q4M2 https://10.0.0.2:7433".into(),
            "10.0.0.2 K7Q4M2".into(),
        ] {
            assert_eq!(read(&text), both, "{text}");
        }
        assert_eq!(read("https://atlas"), Some(("atlas:7433".into(), None)));
        for text in ["", "K7Q4M2"] {
            assert_eq!(read(text), None, "there's nowhere to connect to in {text}");
        }
    }

    #[test]
    fn a_link_names_every_way_in_as_the_gateway_orders_them() {
        let link = |addresses: &[&str]| {
            let addresses: Vec<_> = addresses.iter().map(ToString::to_string).collect();
            invitation(&addresses, "K7Q4M2")
        };
        let both = link(&["100.91.0.2:7433", "192.168.1.40:7433", "127.0.0.1:7433"]);
        assert_eq!(both, "https://100.91.0.2:7433/#K7Q4M2,192.168.1.40:7433");
        let (addresses, code) = read_invitation(&both).unwrap();
        assert_eq!(addresses, ["100.91.0.2:7433", "192.168.1.40:7433"]);
        assert_eq!(code.unwrap().reveal(), "K7Q4M2");
        assert_eq!(link(&["127.0.0.1:7433"]), "https://127.0.0.1:7433/#K7Q4M2");
    }

    #[test]
    fn a_phone_reads_the_link_it_scanned() {
        let addresses = ["100.91.0.2:7433".to_owned(), "192.168.1.40:7433".to_owned()];
        let scanned = phone_invitation(&addresses, "K7Q4M2");
        assert_eq!(
            scanned,
            "meh://pair/100.91.0.2:7433/#K7Q4M2,192.168.1.40:7433"
        );
        let (read, code) = read_invitation(&scanned).unwrap();
        assert_eq!(read, addresses);
        assert_eq!(code.unwrap().reveal(), "K7Q4M2");
    }

    #[test]
    fn messages_are_found_however_the_network_splits_them() {
        let wire =
            b": keep-alive\n\ndata: {\"a\":1}\n\nevent: x\ndata: one\ndata: two\n\ndata: par";
        for size in 1..wire.len() {
            let (mut buffer, mut searched, mut found) = (vec![], 0, vec![]);
            for chunk in wire.chunks(size) {
                buffer.extend_from_slice(chunk);
                while let Some(message) = take_message(&mut buffer, &mut searched) {
                    found.push(String::from_utf8(message).unwrap());
                }
            }
            assert_eq!(found, ["{\"a\":1}", "one\ntwo"], "in chunks of {size}");
            assert_eq!(buffer, b"data: par", "the rest waits for more");
            assert_eq!(searched, buffer.len(), "it's only searched once");
        }
    }
}
