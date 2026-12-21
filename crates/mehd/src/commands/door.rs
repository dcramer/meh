#[cfg(test)]
mod tests;

use super::{Around, outside::Outside};
use crate::{
    streamed::{Moved, Replacing, passed_on},
    way::{ThroughDoor, Way},
};
use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri,
        header::{
            CONNECTION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, LINK, LOCATION,
            PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, TRANSFER_ENCODING,
        },
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::{body::Incoming, server::conn::http1, service::service_fn, upgrade::OnUpgrade};
use hyper_util::rt::TokioIo;
use meh_link::api::door::{AskThroughDoor, FROM_THE_SERVICE};
use serde_json::json;
use std::{
    collections::BTreeSet,
    convert::Infallible,
    io,
    net::Ipv4Addr,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
    time::{sleep, timeout},
};

pub const ITSELF: &str = "run.meh";
const IS_HELD_WITHIN: Duration = Duration::from_secs(30);
const AFTER_A_FAILED_ACCEPT: Duration = Duration::from_millis(200);
const HOP_BY_HOP: [HeaderName; 5] = [
    CONNECTION,
    PROXY_AUTHORIZATION,
    TRANSFER_ENCODING,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
];

pub struct Leads {
    pub ask: AskThroughDoor,
    pub hosts: BTreeSet<String>,
    pub way: Box<dyn Fn() -> Option<Way> + Send + Sync>,
    pub around: Around,
}

pub struct Opened {
    pub port: u16,
    pub key: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Held {
    NotYet,
    Is,
    Over,
}

struct Door {
    key: String,
    leads: Leads,
    outside: Outside,
    over_http: Replacing,
    held: watch::Sender<Held>,
}

enum After {
    HoldsIt,
    Serves(String),
    Passes(TcpStream),
}

type Next = Arc<Mutex<Option<(OnUpgrade, After)>>>;

pub fn key_for(key: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("meh:{key}")))
}

pub async fn open(leads: Leads, until_over: impl Send + 'static) -> Result<Opened, String> {
    let outside = Outside::new(&leads.around)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
    let listener = listener.map_err(|why| why.to_string())?;
    let port = listener.local_addr().map_err(|why| why.to_string())?.port();
    let key = format!("{:032x}", rand::random::<u128>());
    let over_http = Replacing::over_http(leads.hosts.iter().cloned());
    let door = Arc::new(Door {
        key: key.clone(),
        leads,
        outside,
        over_http,
        held: watch::Sender::new(Held::NotYet),
    });
    tokio::spawn(async move {
        door.lets_in(listener).await;
        drop(until_over);
    });
    Ok(Opened { port, key })
}

fn no(why: &str) -> Response<Body> {
    refused(StatusCode::FORBIDDEN, why)
}

fn refused(status: StatusCode, why: &str) -> Response<Body> {
    let why = json!({"detail": why, "message": why}).to_string();
    let mut answer = Response::new(Body::from(why));
    *answer.status_mut() = status;
    let json = HeaderValue::from_static("application/json");
    answer.headers_mut().insert(CONTENT_TYPE, json);
    answer
}

fn wants_the_key() -> Response<Body> {
    let status = StatusCode::PROXY_AUTHENTICATION_REQUIRED;
    let mut answer = refused(status, "this needs the key of the command that runs");
    let how = HeaderValue::from_static("Basic realm=\"meh\"");
    answer.headers_mut().insert(PROXY_AUTHENTICATE, how);
    answer
}

fn is_json(headers: &HeaderMap) -> bool {
    let kind = headers.get(CONTENT_TYPE).and_then(|it| it.to_str().ok());
    let kind = kind.and_then(|it| it.split(';').next()).unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    kind == "application/json" || kind.ends_with("+json")
}

impl Door {
    async fn lets_in(self: Arc<Self>, listener: TcpListener) {
        let mut is_over = Box::pin(self.clone().is_over());
        let mut all = JoinSet::new();
        loop {
            tokio::select! {
                () = &mut is_over => return,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        let _ = stream.set_nodelay(true);
                        all.spawn(self.clone().serves(TokioIo::new(stream), None));
                    }
                    Err(_) => sleep(AFTER_A_FAILED_ACCEPT).await,
                },
                Some(_) = all.join_next() => {}
            }
        }
    }

    async fn is_over(self: Arc<Self>) {
        let mut held = self.held.subscribe();
        let begins = held.wait_for(|held| *held != Held::NotYet);
        if timeout(IS_HELD_WITHIN, begins).await.is_ok() {
            let _ = held.wait_for(|held| *held == Held::Over).await;
        }
    }

    fn serves<Io>(
        self: Arc<Self>,
        io: Io,
        within: Option<String>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>>
    where
        Io: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    {
        Box::pin(async move {
            let next = Next::default();
            let answers = service_fn(|request| {
                let (door, within, next) = (self.clone(), within.clone(), next.clone());
                async move { Ok::<_, Infallible>(door.answers(within, &next, request).await) }
            });
            let served = http1::Builder::new().serve_connection(io, answers);
            if served.with_upgrades().await.is_err() {
                return;
            }
            let Some((upgrades, after)) = next.lock().unwrap().take() else {
                return;
            };
            let Ok(tunnel) = upgrades.await else {
                return;
            };
            let mut tunnel = TokioIo::new(tunnel);
            match after {
                After::HoldsIt => {
                    let mut said = [0; 64];
                    while tunnel.read(&mut said).await.is_ok_and(|read| read > 0) {}
                    self.held.send_replace(Held::Over);
                }
                After::Serves(host) => self.serves(tunnel.into_inner(), Some(host)).await,
                After::Passes(mut there) => {
                    let _ = tokio::io::copy_bidirectional(&mut tunnel, &mut there).await;
                }
            }
        })
    }

    async fn answers(
        &self,
        within: Option<String>,
        next: &Next,
        mut request: Request<Incoming>,
    ) -> Response<Body> {
        if within.is_none() {
            match request.headers().get(PROXY_AUTHORIZATION) {
                None => return wants_the_key(),
                Some(key) if *key == *key_for(&self.key) => {}
                Some(_) => return no("that command isn't running any more"),
            }
        }
        if request.method() == Method::CONNECT {
            let to = self.leads_to(request.uri()).await;
            return match to {
                Ok(after) => {
                    let upgrades = hyper::upgrade::on(&mut request);
                    *next.lock().unwrap() = Some((upgrades, after));
                    Response::default()
                }
                Err(refused) => refused,
            };
        }
        let uri = request.uri();
        let host = within.or_else(|| Some(uri.host()?.to_ascii_lowercase()));
        let Some(host) = host else {
            return refused(StatusCode::BAD_REQUEST, "that names no host");
        };
        let is_plain = matches!(uri.scheme_str(), None | Some("http"));
        match self.leads.hosts.contains(&host) {
            true if is_plain && matches!(uri.port_u16(), None | Some(80)) => {
                self.asks_the_gateway(&host, request).await
            }
            true => no(&format!("{host} is only behind this at http://{host}")),
            false => self.asks_from_here(&host, request).await,
        }
    }

    async fn leads_to(&self, to: &Uri) -> Result<After, Response<Body>> {
        let named = to.host().map(str::to_ascii_lowercase).zip(to.port_u16());
        let Some((host, port)) = named else {
            return Err(refused(StatusCode::BAD_REQUEST, "that names no host"));
        };
        if host == ITSELF {
            let is_first = self.held.send_if_modified(|held| {
                let is_first = *held == Held::NotYet;
                if is_first {
                    *held = Held::Is;
                }
                is_first
            });
            return is_first
                .then_some(After::HoldsIt)
                .ok_or_else(|| no("that command runs already"));
        }
        match self.leads.hosts.contains(&host) {
            true if port == 80 => Ok(After::Serves(host)),
            true => Err(no(&format!("{host} is only behind this at http://{host}"))),
            false => {
                let there = self.outside.reaches(&host, port).await;
                there.map(After::Passes).map_err(|why| {
                    let why = format!("couldn't reach {host}: {why}");
                    refused(StatusCode::BAD_GATEWAY, &why)
                })
            }
        }
    }

    async fn asks_the_gateway(&self, host: &str, request: Request<Incoming>) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
        let Some(way) = (self.leads.way)() else {
            let why = "this device isn't connected to the gateway";
            return refused(StatusCode::BAD_GATEWAY, why);
        };
        let is_a_head = parts.method == Method::HEAD;
        let errand = ThroughDoor {
            asked: AskThroughDoor {
                url: format!("https://{host}{path}"),
                ..self.leads.ask.clone()
            },
            method: parts.method,
            headers: self.without_the_key(parts.headers),
            body: Body::new(body),
        };
        let answer = way.through_door(errand).await;
        let (mut parts, body) = answer.into_parts();
        HOP_BY_HOP
            .iter()
            .for_each(|name| drop(parts.headers.remove(name)));
        if parts.headers.remove(FROM_THE_SERVICE).is_none() {
            let why = axum::body::to_bytes(body, usize::MAX).await;
            let why = String::from_utf8_lossy(&why.unwrap_or_default())
                .trim()
                .to_owned();
            return refused(parts.status, &why);
        }
        for name in [LINK, LOCATION] {
            if let Some(value) = parts.headers.get_mut(&name)
                && let Ok(over_http) = self.over_http.whole(value.as_bytes()).try_into()
            {
                *value = over_http;
            }
        }
        let is_readable = is_json(&parts.headers) && !parts.headers.contains_key(CONTENT_ENCODING);
        if is_a_head || !is_readable {
            return Response::from_parts(parts, body);
        }
        parts.headers.remove(CONTENT_LENGTH);
        let body = passed_on(
            body.into_data_stream(),
            self.over_http.clone(),
            Moved::now(),
        );
        Response::from_parts(parts, body)
    }

    async fn asks_from_here(&self, host: &str, request: Request<Incoming>) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let failed = |why: &str| {
            let why = format!("couldn't reach {host}: {why}");
            refused(StatusCode::BAD_GATEWAY, &why)
        };
        let Ok(url) = parts.uri.to_string().parse() else {
            return failed("that isn't an address");
        };
        let mut asks = reqwest::Request::new(parts.method, url);
        *asks.headers_mut() = self.without_the_key(parts.headers);
        let has_a_body = !hyper::body::Body::is_end_stream(&body);
        if has_a_body {
            let body = Body::new(body).into_data_stream();
            *asks.body_mut() = Some(reqwest::Body::wrap_stream(body));
        }
        match self.outside.asks(asks).await {
            Ok(answer) => {
                let (status, mut headers) = (answer.status(), answer.headers().clone());
                HOP_BY_HOP
                    .iter()
                    .for_each(|name| drop(headers.remove(name)));
                let mut its = Response::new(Body::from_stream(answer.bytes_stream()));
                (*its.status_mut(), *its.headers_mut()) = (status, headers);
                its
            }
            Err(why) => failed(&why),
        }
    }

    fn without_the_key(&self, mut headers: HeaderMap) -> HeaderMap {
        let has_it = |value: &HeaderValue| {
            let has_it = |text: &[u8]| {
                let mut parts = text.windows(self.key.len());
                parts.any(|part| part == self.key.as_bytes())
            };
            let coded = value.as_bytes().strip_prefix(b"Basic ");
            let coded = coded.and_then(|coded| STANDARD.decode(coded).ok());
            has_it(value.as_bytes()) || coded.is_some_and(|text| has_it(&text))
        };
        let named = headers.iter().filter(|(_, value)| has_it(value));
        let mut named: Vec<_> = named.map(|(name, _)| name.clone()).collect();
        named.extend(HOP_BY_HOP);
        named.iter().for_each(|name| drop(headers.remove(name)));
        headers
    }
}

pub fn hold(port: u16, key: &str) -> io::Result<std::net::TcpStream> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    let key = key_for(key);
    let asks = format!(
        "CONNECT {ITSELF}:80 HTTP/1.1\r\nHost: {ITSELF}\r\n{PROXY_AUTHORIZATION}: {key}\r\n\r\n"
    );
    stream.write_all(asks.as_bytes())?;
    let mut said = BufReader::with_capacity(1, stream.try_clone()?).lines();
    let status = said.next().transpose()?.unwrap_or_default();
    if status.split(' ').nth(1) != Some("200") {
        return Err(io::Error::other("the way to it is closed again"));
    }
    while said
        .next()
        .transpose()?
        .is_some_and(|line| !line.is_empty())
    {}
    Ok(stream)
}
