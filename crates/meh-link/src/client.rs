//! Talks to a gateway: used by apps, the `meh` CLI, and workers' links.

use crate::{
    api::{
        Challenge, DEFAULT_PORT, Moved, PairFinish, PairFinished, PairStart, PairStarted, Problem,
        SignIn, Token, proof_of_key,
    },
    keys::{DeviceKey, PublicKey, Purpose},
    pairing::{Bytes, Code, Fingerprint, Introduction, Joining, PairError},
    shared::State,
    tls,
};
use meh_proto::id::DeviceId;
use reqwest::{Method, Response, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tracing::{Instrument, field::Empty};

/// A gateway this device has paired with. Safe to keep in a plain file: it says
/// whom to trust, and gives nothing away.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paired {
    /// This device's own ID.
    pub device: DeviceId,
    pub gateway: DeviceId,
    pub gateway_key: PublicKey,
    pub gateway_name: String,
    pub addresses: Vec<String>,
    pub certificate: Bytes,
}

impl Moved {
    /// How `device` belongs to it.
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

impl Paired {
    /// The same device, with the gateway its own one says took over.
    pub fn with(&self, moved: &Moved) -> Self {
        let mut new = moved.paired(self.device);
        // An app that carries this link over SSH goes on doing that (GW22).
        let carried = self.addresses.iter();
        let carried = carried.filter(|address| address.starts_with("127."));
        new.addresses.extend(carried.cloned());
        new
    }

    /// Where this gateway is, for a device that looks for it somewhere else.
    pub fn moved(&self) -> Moved {
        let all = self.addresses.iter();
        let outside: Vec<_> = all.filter(|a| !a.starts_with("127.")).cloned().collect();
        Moved {
            gateway: self.gateway,
            key: self.gateway_key,
            name: self.gateway_name.clone(),
            addresses: if outside.is_empty() {
                self.addresses.clone()
            } else {
                outside
            },
            certificate: self.certificate.clone(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("can't reach the gateway at {address}. Is it running, and are you on its network?")]
    Unreachable { address: String },
    #[error("the connection to the gateway was lost")]
    Lost,
    #[error("the gateway at {address} isn't the one you paired with, so nothing was sent to it")]
    WrongGateway { address: String },
    #[error("{message}")]
    Refused { status: u16, message: String },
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

const CONNECT: Duration = Duration::from_secs(5);
/// Streams send something at least every 15 seconds. This long without anything
/// means the connection is dead, even if the system hasn't noticed.
const SILENCE: Duration = Duration::from_secs(40);

/// Whether anything listens at one of these. Says nothing about what it is.
pub async fn can_reach(addresses: &[String]) -> bool {
    const REACH: Duration = Duration::from_secs(3);
    for address in addresses {
        let connect = tokio::net::TcpStream::connect(address);
        if let Ok(Ok(_)) = tokio::time::timeout(REACH, connect).await {
            return true;
        }
    }
    false
}

fn http(tls: rustls::ClientConfig) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        // Gateways are on your own network. A proxy would see an unknown certificate.
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT)
        .read_timeout(SILENCE)
        .build()
        .map_err(|e| ClientError::Tls(e.to_string()))
}

fn failed(error: &reqwest::Error, address: &str) -> ClientError {
    let address = address.to_owned();
    if refused_certificate(error) {
        return ClientError::WrongGateway { address };
    }
    if error.is_connect() || error.is_timeout() {
        return ClientError::Unreachable { address };
    }
    ClientError::Lost
}

/// Whether [`tls`] refused the certificate, however deep that's buried. An
/// `io::Error` doesn't give what it wraps as its source, so both have to be tried.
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

async fn read<T: DeserializeOwned>(response: Response) -> Result<T> {
    let response = check(response).await?;
    let body = response.bytes().await.map_err(|_| ClientError::Lost)?;
    serde_json::from_slice(&body).map_err(|e| ClientError::Unreadable(e.to_string()))
}

async fn check(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.bytes().await.unwrap_or_default();
    let problem = serde_json::from_slice(&body).unwrap_or_else(|_| Problem {
        error: format!("the gateway answered {status}"),
        moved: None,
    });
    Err(match problem.moved {
        Some(moved) => ClientError::Moved(moved),
        None => ClientError::Refused {
            status: status.as_u16(),
            message: problem.error,
        },
    })
}

/// Send a request, in a span of its own that the gateway carries on.
async fn send(
    request: reqwest::RequestBuilder,
    method: &Method,
    address: &str,
    path: &str,
) -> Result<Response> {
    let template = template(path);
    let (host, port) = address.rsplit_once(':').unwrap_or((address, ""));
    let span = tracing::info_span!(
        "http.client",
        sentry.op = "http.client",
        sentry.name = format!("{method} {template}"),
        otel.kind = "client",
        otel.status_code = Empty,
        "error.type" = Empty,
        http.request.method = method.as_str(),
        http.response.status_code = Empty,
        server.address = host,
        server.port = port.parse::<u16>().ok(),
        url.template = template,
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
            if status.is_client_error() || status.is_server_error() {
                meh_telemetry::failed(&span, status.as_str());
            }
        }
        Err(error) if error.is_timeout() => meh_telemetry::failed(&span, "timeout"),
        Err(error) if error.is_connect() => meh_telemetry::failed(&span, "connection_error"),
        Err(_) => meh_telemetry::failed(&span, "_OTHER"),
    }
    result.map_err(|error| failed(&error, address))
}

/// `/v1/threads/0abc/log?after=3` becomes `/v1/threads/{thread}/log`, so the same
/// requests have the same name.
fn template(path: &str) -> String {
    let path = path.split('?').next().unwrap_or_default();
    let mut out = String::new();
    let mut above = "";
    for part in path.split('/').skip(1) {
        out.push('/');
        match above {
            "threads" | "blobs" | "workers" | "terminals" => {
                out.push_str(&format!("{{{}}}", above.trim_end_matches('s')));
            }
            _ => out.push_str(part),
        }
        above = part;
    }
    out
}

/// Without a token, for what comes before having one.
async fn post<T: DeserializeOwned>(
    http: &reqwest::Client,
    address: &str,
    path: &str,
    body: &impl Serialize,
) -> Result<T> {
    let body = serde_json::to_vec(body).expect("requests always serialize");
    let request = http.post(format!("https://{address}{path}"));
    let request = request
        .header("content-type", "application/json")
        .body(body);
    read(send(request, &Method::POST, address, path).await?).await
}

/// `192.168.1.24`, `atlas:7433` and a pasted `https://atlas:7433/` all work.
pub fn read_address(text: &str) -> String {
    let text = text.split_once('#').map_or(text, |(address, _)| address);
    let text = text
        .trim()
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let has_port = match text.rsplit_once(':') {
        // Bare IPv6 addresses are full of colons.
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

/// A link that has the code in it too, so there's one thing to pass on. What's after the
/// `#` isn't sent to anyone, even if it's opened in a browser.
pub fn invitation(address: &str, code: &str) -> String {
    format!("https://{address}/#{code}")
}

/// The address, and the code if it's there, in whatever somebody pasted: a link, an
/// address, or everything a command printed.
pub fn read_invitation(text: &str) -> Option<(String, Option<Code>)> {
    let words = || text.split_whitespace();
    let is_code = |word: &&str| word.parse::<Code>().is_ok() && *word == word.to_uppercase();
    let link = words()
        .find(|word| word.starts_with("https://"))
        .or_else(|| words().find(|word| word.contains(['.', ':'])))
        .or_else(|| words().find(|word| !is_code(word)))?;
    let inside = link.split_once('#').map_or("", |(_, code)| code);
    let beside = || words().find(is_code).and_then(|word| word.parse().ok());
    Some((read_address(link), inside.parse().ok().or_else(beside)))
}

/// Join the gateway at `address`, such as `192.168.1.24:7433`. `own_code` is for a
/// code this device made up and showed.
pub async fn pair(
    address: &str,
    code: &Code,
    own_code: bool,
    introduction: Introduction,
) -> Result<(Paired, Option<String>)> {
    let (tls, seen) = tls::noting().map_err(|e| ClientError::Tls(e.to_string()))?;
    let http = http(tls)?;
    let (joining, message) = Joining::start(code);
    let started: PairStarted = post(
        &http,
        address,
        "/v1/pair/start",
        &PairStart { message, own_code },
    )
    .await?;
    let seen: Fingerprint = *seen.get().ok_or(ClientError::Lost)?;
    let (proving, confirmation) = joining.prove(&started.message, seen, &introduction)?;
    let device = introduction.id;
    let finish = PairFinish {
        attempt: started.attempt,
        introduction,
        confirmation,
    };
    let finished: PairFinished = post(&http, address, "/v1/pair/finish", &finish).await?;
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

#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    paired: Paired,
    /// Where the gateway may be. The one that last worked comes first.
    addresses: std::sync::Mutex<Vec<String>>,
    key: DeviceKey,
    http: reqwest::Client,
    token: Mutex<Option<(String, Instant)>>,
}

impl Client {
    pub fn new(paired: Paired, key: DeviceKey) -> Result<Self> {
        let expected = crate::shared::certificate(&paired.certificate)
            .ok_or_else(|| ClientError::Tls("the saved certificate is damaged".to_owned()))?;
        let tls = tls::pinned(expected).map_err(|e| ClientError::Tls(e.to_string()))?;
        let token = Mutex::default();
        Ok(Self(Arc::new(Inner {
            addresses: std::sync::Mutex::new(paired.addresses.clone()),
            paired,
            key,
            http: http(tls)?,
            token,
        })))
    }

    pub fn paired(&self) -> &Paired {
        &self.0.paired
    }

    /// Where the gateway may be, the likeliest first.
    pub fn addresses(&self) -> Vec<String> {
        self.0.addresses.lock().unwrap().clone()
    }

    /// The gateway says where it can be reached, and that changes with the network it's
    /// on. Answers with every address worth keeping, if there's a new one.
    pub fn learn(&self, state: &State) -> Option<Vec<String>> {
        let gateway = state
            .devices
            .get(&self.0.paired.gateway)?
            .gateway
            .as_ref()?;
        let mut held = self.0.addresses.lock().unwrap();
        let all = merge(&held, &gateway.addresses)?;
        held.clone_from(&all);
        Some(all)
    }

    /// Sign something as this device.
    pub fn key(&self) -> &DeviceKey {
        &self.0.key
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        read(self.request(Method::GET, path, None).await?).await
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let body = serde_json::to_vec(body).expect("requests always serialize");
        read(self.request(Method::POST, path, Some(body)).await?).await
    }

    /// Something that isn't JSON, with its type.
    pub async fn bytes(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let response = check(self.request(Method::GET, path, None).await?).await?;
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok());
        let kind = kind.unwrap_or("application/octet-stream").to_owned();
        let body = response.bytes().await.map_err(|_| ClientError::Lost)?;
        Ok((kind, body.to_vec()))
    }

    /// Read a stream of JSON messages. It ends with an error when the connection is
    /// lost, and never by itself.
    pub async fn stream<T: DeserializeOwned>(&self, path: &str) -> Result<Stream<T>> {
        let response = check(self.request(Method::GET, path, None).await?).await?;
        Ok(Stream {
            response,
            buffer: vec![],
            message: std::marker::PhantomData,
        })
    }

    async fn request(&self, method: Method, path: &str, body: Option<Vec<u8>>) -> Result<Response> {
        let mut last = None;
        for address in self.addresses() {
            match self
                .request_at(&address, method.clone(), path, body.clone())
                .await
            {
                // Nothing was sent, so trying the next address can't do it twice.
                Err(error @ ClientError::Unreachable { .. }) => last = Some(error),
                // Another computer has that address now. It matters only if there's
                // nowhere else the gateway could turn up.
                Err(error @ ClientError::WrongGateway { .. }) => last = last.or(Some(error)),
                Ok(response) => {
                    self.found_at(&address);
                    return Ok(response);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or(ClientError::Lost))
    }

    fn found_at(&self, address: &str) {
        let mut addresses = self.0.addresses.lock().unwrap();
        if let Some(at) = addresses.iter().position(|known| known == address) {
            addresses[..=at].rotate_right(1);
        }
    }

    async fn request_at(
        &self,
        address: &str,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Response> {
        let mut fresh = false;
        loop {
            let token = self.token(address, fresh).await?;
            let mut request = self
                .0
                .http
                .request(method.clone(), format!("https://{address}{path}"))
                .bearer_auth(token);
            if let Some(body) = &body {
                request = request
                    .header("content-type", "application/json")
                    .body(body.clone());
            }
            let response = send(request, &method, address, path).await?;
            // The gateway restarted, or the token just ran out.
            if response.status() != StatusCode::UNAUTHORIZED || fresh {
                return Ok(response);
            }
            fresh = true;
        }
    }

    /// Prove we hold our key, for a token that lasts minutes (T5).
    async fn token(&self, address: &str, fresh: bool) -> Result<String> {
        let mut held = self.0.token.lock().await;
        if let Some((token, until)) = held.as_ref().filter(|_| !fresh)
            && *until > Instant::now()
        {
            return Ok(token.clone());
        }
        let http = &self.0.http;
        let Challenge { challenge } = post(http, address, "/v1/challenge", &()).await?;
        let proof = proof_of_key(self.0.paired.gateway, &challenge);
        let signature = Bytes(self.0.key.sign(Purpose::SignIn, &proof));
        let sign_in = SignIn {
            device: self.0.paired.device,
            challenge,
            signature,
        };
        let token: Token = post(http, address, "/v1/token", &sign_in).await?;
        // Renewed early, so it can't run out between checking it and using it.
        let life = Duration::from_millis(token.expires_in_ms).mul_f32(0.8);
        *held = Some((token.token.clone(), Instant::now() + life));
        Ok(token.token)
    }
}

pub struct Stream<T> {
    response: Response,
    buffer: Vec<u8>,
    message: std::marker::PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned> Stream<T> {
    pub async fn next(&mut self) -> Result<T> {
        loop {
            if let Some(message) = take_message(&mut self.buffer) {
                return serde_json::from_slice(&message)
                    .map_err(|e| ClientError::Unreadable(e.to_string()));
            }
            match self.response.chunk().await {
                Ok(Some(chunk)) => self.buffer.extend_from_slice(&chunk),
                Ok(None) | Err(_) => return Err(ClientError::Lost),
            }
        }
    }
}

/// Take the next Server-Sent Event's data from the front of `buffer`. Comments,
/// which keep the connection alive, are skipped.
fn take_message(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    loop {
        let end = buffer.windows(2).position(|pair| pair == b"\n\n")?;
        let block: Vec<u8> = buffer.drain(..end + 2).collect();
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

/// The address that works, what the gateway says, then what it said before.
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
    // A laptop sees many networks.
    all.truncate(8);
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let (address, code) = read_invitation(text)?;
            Some((address, code.map(|code| code.reveal().to_owned())))
        };
        let both = Some(("10.0.0.2:7433".to_owned(), Some("K7Q4M2".to_owned())));
        let link = invitation("10.0.0.2:7433", "K7Q4M2");
        for text in [
            link.clone(),
            format!(
                "{link}\n\nPaste that link into meh on another device.\nmeh join 10.0.0.2:7433"
            ),
            // As older versions show them, in one go or typed over.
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
    fn messages_are_found_however_the_network_splits_them() {
        let wire =
            b": keep-alive\n\ndata: {\"a\":1}\n\nevent: x\ndata: one\ndata: two\n\ndata: par";
        for size in 1..wire.len() {
            let (mut buffer, mut found) = (vec![], vec![]);
            for chunk in wire.chunks(size) {
                buffer.extend_from_slice(chunk);
                while let Some(message) = take_message(&mut buffer) {
                    found.push(String::from_utf8(message).unwrap());
                }
            }
            assert_eq!(found, ["{\"a\":1}", "one\ntwo"], "in chunks of {size}");
            assert_eq!(buffer, b"data: par", "the rest waits for more");
        }
    }
}
