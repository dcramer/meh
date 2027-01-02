use super::access::COOKIE_PREFIX;
use axum::http::{
    HeaderMap, HeaderValue,
    header::{COOKIE, HOST, LOCATION, ORIGIN, REFERER, SET_COOKIE},
};
use meh_client::{local_host::LocalHost, tabs::local_port};
use url::{Position, Url};

#[derive(Clone)]
pub(super) struct Rewrite {
    own_host: String,
    own_origin: String,
    remote_port: u16,
    remote_host: String,
}

impl Rewrite {
    pub(super) fn new(host: &LocalHost, port: u16, remote_port: u16) -> Self {
        let own_host = with_port(&host.name(), port);
        Self {
            own_origin: format!("http://{own_host}"),
            own_host,
            remote_port,
            remote_host: with_port("localhost", remote_port),
        }
    }

    pub(super) fn own_host(&self) -> &str {
        &self.own_host
    }

    pub(super) fn own_origin(&self) -> &str {
        &self.own_origin
    }

    pub(super) fn own_url(&self, url: &str) -> String {
        let parsed = Url::parse(url);
        let rest = parsed
            .as_ref()
            .map_or("/", |url| &url[Position::BeforePath..]);
        format!("{}{rest}", self.own_origin)
    }

    pub(super) fn request(&self, headers: &mut HeaderMap) {
        if let Ok(host) = HeaderValue::from_str(&self.remote_host) {
            headers.insert(HOST, host);
        }
        for name in [ORIGIN, REFERER] {
            let sent = headers.get(&name).and_then(|sent| sent.to_str().ok());
            let rest = sent.and_then(|sent| sent.strip_prefix(&self.own_origin));
            let Some(rest) = rest.filter(|rest| rest.is_empty() || rest.starts_with('/')) else {
                continue;
            };
            let there = format!("http://{}{rest}", self.remote_host);
            if let Ok(there) = HeaderValue::from_str(&there) {
                headers.insert(name, there);
            }
        }
        let cookies = headers.get_all(COOKIE).iter();
        let cookies: Vec<_> = cookies.filter_map(without_own_cookies).collect();
        headers.remove(COOKIE);
        for cookie in cookies {
            headers.append(COOKIE, cookie);
        }
    }

    pub(super) fn response(&self, headers: &mut HeaderMap) {
        let location = headers.get(LOCATION).and_then(|to| to.to_str().ok());
        let is_there = |to: &&str| local_port(to) == Some(self.remote_port);
        if let Some(to) = location.filter(is_there)
            && let Ok(own) = HeaderValue::from_str(&self.own_url(to))
        {
            headers.insert(LOCATION, own);
        }
        let cookies = headers.get_all(SET_COOKIE).iter();
        let cookies: Vec<_> = cookies.map(without_domain).collect();
        headers.remove(SET_COOKIE);
        for cookie in cookies {
            headers.append(SET_COOKIE, cookie);
        }
    }
}

fn with_port(host: &str, port: u16) -> String {
    match port {
        80 => host.to_owned(),
        port => format!("{host}:{port}"),
    }
}

fn kept_parts(value: &HeaderValue, keeps: impl Fn(usize, &[u8]) -> bool) -> Option<HeaderValue> {
    let parts = value.as_bytes().split(|byte| *byte == b';');
    let parts = parts.map(<[u8]>::trim_ascii).enumerate();
    let parts = parts.filter(|(at, part)| keeps(*at, part));
    let parts: Vec<_> = parts.map(|(_, part)| part).collect();
    let joined = Some(parts.join(&b"; "[..])).filter(|all| !all.is_empty())?;
    HeaderValue::from_bytes(&joined).ok()
}

fn without_own_cookies(value: &HeaderValue) -> Option<HeaderValue> {
    kept_parts(value, |_, part| !part.starts_with(COOKIE_PREFIX.as_bytes()))
}

fn without_domain(value: &HeaderValue) -> HeaderValue {
    let is_domain = |part: &[u8]| {
        let name = part.split(|byte| *byte == b'=').next().unwrap_or_default();
        name.trim_ascii().eq_ignore_ascii_case(b"domain")
    };
    kept_parts(value, |at, part| at == 0 || !is_domain(part)).unwrap_or_else(|| value.clone())
}
