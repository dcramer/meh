use super::headers::Rewrite;
use axum::http::{
    HeaderMap, Method, Request,
    header::{COOKIE, HOST, ORIGIN},
};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

pub(super) const ENTRY_PATH: &str = "/.meh/open/";
pub(super) const COOKIE_PREFIX: &str = "meh-proxy-";
const TICKET_LASTS: Duration = Duration::from_secs(60);

type Sum = [u8; 32];

pub(super) struct Access {
    cookie_name: String,
    secret: String,
    tickets: Mutex<HashMap<Sum, Ticket>>,
}

struct Ticket {
    url: String,
    until: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Allowed,
    Starts { url: String, cookie: String },
    Refused,
}

fn random() -> String {
    format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}

fn sum(of: &str) -> Sum {
    Sha256::digest(of).into()
}

fn only<'a>(headers: &'a HeaderMap, name: impl axum::http::header::AsHeaderName) -> Said<'a> {
    let mut all = headers.get_all(name).iter();
    match (all.next(), all.next()) {
        (None, _) => Said::Nothing,
        (Some(value), None) => value.to_str().map_or(Said::Unclear, Said::This),
        (Some(_), Some(_)) => Said::Unclear,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Said<'a> {
    Nothing,
    This(&'a str),
    Unclear,
}

impl Access {
    pub(super) fn new(port: u16) -> Self {
        Self {
            cookie_name: format!("{COOKIE_PREFIX}{port}"),
            secret: random(),
            tickets: Mutex::default(),
        }
    }

    pub(super) fn issue(&self, url: String) -> String {
        self.issue_until(url, Instant::now() + TICKET_LASTS)
    }

    fn issue_until(&self, url: String, until: Instant) -> String {
        let ticket = random();
        let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
        tickets.retain(|_, its| its.until > Instant::now());
        tickets.insert(sum(&ticket), Ticket { url, until });
        ticket
    }

    fn redeem(&self, ticket: &str) -> Option<String> {
        let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
        let its = tickets.remove(&sum(ticket))?;
        (its.until > Instant::now()).then_some(its.url)
    }

    pub(super) fn check<B>(&self, request: &Request<B>, rewrite: &Rewrite) -> Entry {
        let headers = request.headers();
        let is_own_host = matches!(only(headers, HOST), Said::This(host)
            if host.eq_ignore_ascii_case(rewrite.own_host()));
        if !is_own_host || request.method() == Method::CONNECT {
            return Entry::Refused;
        }
        if let Some(ticket) = request.uri().path().strip_prefix(ENTRY_PATH) {
            if request.method() == Method::GET
                && let Some(url) = self.redeem(ticket)
            {
                let cookie = self.set_cookie();
                return Entry::Starts { url, cookie };
            }
            return Entry::Refused;
        }
        if self.has_cookie(headers) && comes_from_itself(request, rewrite) {
            Entry::Allowed
        } else {
            Entry::Refused
        }
    }

    fn set_cookie(&self) -> String {
        let Self {
            cookie_name,
            secret,
            ..
        } = self;
        format!("{cookie_name}={secret}; HttpOnly; SameSite=Lax; Path=/")
    }

    fn has_cookie(&self, headers: &HeaderMap) -> bool {
        let wanted = sum(&self.secret);
        let sent = headers.get_all(COOKIE).iter();
        let sent = sent.filter_map(|cookies| cookies.to_str().ok());
        let mut sent = sent.flat_map(|cookies| cookies.split(';'));
        sent.any(|cookie| {
            let (name, value) = cookie.trim().split_once('=').unwrap_or_default();
            name == self.cookie_name && sum(value) == wanted
        })
    }
}

fn comes_from_itself<B>(request: &Request<B>, rewrite: &Rewrite) -> bool {
    let headers = request.headers();
    let site = only(headers, "sec-fetch-site");
    let is_same_origin = site == Said::This("same-origin");
    let is_own_origin = match only(headers, ORIGIN) {
        Said::Nothing => true,
        Said::This("null") => is_same_origin,
        Said::This(origin) => origin == rewrite.own_origin(),
        Said::Unclear => false,
    };
    let opens_a_page = request.method() == Method::GET
        && only(headers, "sec-fetch-mode") == Said::This("navigate")
        && only(headers, "sec-fetch-dest") == Said::This("document");
    let is_allowed_site = match site {
        Said::Nothing | Said::This("same-origin" | "none") => true,
        _ => opens_a_page,
    };
    is_own_origin && is_allowed_site
}
