#[cfg(test)]
mod tests;

use aws_lc_rs::constant_time::verify_slices_are_equal;
use axum::http::{
    HeaderValue, Method, Request,
    header::{CONTENT_LENGTH, HOST, TRANSFER_ENCODING},
    uri::Authority,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::server::conn::http1;
use hyper_util::rt::TokioTimer;
use std::time::Duration;

const LONGEST_HEAD: usize = 64 * 1024;
const SAYS_WHAT_IT_WANTS_WITHIN: Duration = Duration::from_secs(2 * 60);
const OVER_HTTP: u16 = 80;
pub const ENCRYPTED: u16 = 443;

pub const NAMES_NO_HOST: &str = "this is a proxy, and that names no host";
pub const TWO_HOSTS: &str = "that names two hosts";
pub const ODD: &str = "meh can't tell what that asks for";

pub fn server() -> http1::Builder {
    let mut server = http1::Builder::new();
    server
        .timer(TokioTimer::new())
        .header_read_timeout(SAYS_WHAT_IT_WANTS_WITHIN)
        .max_buf_size(LONGEST_HEAD);
    server
}

pub fn key_for(key: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("meh:{key}")))
}

pub fn is_key(said: &[u8], key: &str) -> bool {
    verify_slices_are_equal(said, key.as_bytes()).is_ok()
}

#[derive(Clone, Copy, Debug)]
pub enum Asked<'a> {
    OfAProxy,
    Within(&'a str),
    OverASocket,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub is_encrypted: bool,
}

fn read(authority: &Authority, usual: Option<u16>) -> Result<(String, u16), &'static str> {
    let (host, port) = (authority.host(), authority.port_u16());
    let is_only_a_host = authority.as_str() == host;
    let port = port.or(usual.filter(|_| is_only_a_host)).ok_or(ODD)?;
    if host.is_empty() || authority.as_str().contains('@') {
        return Err(ODD);
    }
    Ok((host.to_ascii_lowercase(), port))
}

fn named(host: &HeaderValue, usual: u16) -> Result<(String, u16), &'static str> {
    let host = host.to_str().ok().and_then(|it| it.parse().ok());
    read(&host.ok_or(ODD)?, Some(usual))
}

impl Target {
    pub fn of<B>(request: &Request<B>, asked: Asked) -> Result<Self, &'static str> {
        let (uri, headers) = (request.uri(), request.headers());
        let is_connect = request.method() == Method::CONNECT;
        let has_a_body = headers.contains_key(TRANSFER_ENCODING)
            || headers.get_all(CONTENT_LENGTH).iter().any(|it| it != "0");
        if is_connect && (has_a_body || !matches!(asked, Asked::OfAProxy)) {
            return Err(ODD);
        }
        let mut hosts = headers.get_all(HOST).iter();
        let (host, another) = (hosts.next(), hosts.next());
        if another.is_some() {
            return Err(TWO_HOSTS);
        }
        let is_encrypted = match uri.scheme_str() {
            None => matches!(asked, Asked::OverASocket),
            Some("http") => false,
            Some("https") => true,
            Some(_) => return Err(ODD),
        };
        let usual = if is_encrypted { ENCRYPTED } else { OVER_HTTP };
        let in_its_address = uri.authority();
        let in_its_address = in_its_address.map(|it| read(it, (!is_connect).then_some(usual)));
        let (host_there, port) = match (in_its_address.transpose()?, asked) {
            (Some(_), Asked::OverASocket) => return Err(ODD),
            (Some(to), Asked::Within(host)) if to != (host.to_owned(), OVER_HTTP) => {
                return Err(TWO_HOSTS);
            }
            (_, Asked::Within(_)) if is_encrypted => return Err(ODD),
            (_, Asked::Within(host)) => (host.to_owned(), OVER_HTTP),
            (Some(to), Asked::OfAProxy) => to,
            (None, Asked::OverASocket) => named(host.ok_or(NAMES_NO_HOST)?, usual)?,
            (None, Asked::OfAProxy) => return Err(NAMES_NO_HOST),
        };
        let to = (host_there, port);
        if let Some(host) = host
            && named(host, to.1)? != to
        {
            return Err(TWO_HOSTS);
        }
        let (host, port) = to;
        Ok(Self {
            host,
            port,
            is_encrypted,
        })
    }
}
