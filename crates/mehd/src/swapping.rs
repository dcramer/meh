use crate::streamed::{Moved, Replacing, passed_on, until};
use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderName, HeaderValue, Method,
        header::{
            ACCEPT_ENCODING, AUTHORIZATION, CONNECTION, CONTENT_ENCODING, COOKIE, EXPECT, HOST,
            PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, SET_COOKIE, TE, TRAILER, TRANSFER_ENCODING,
            UPGRADE,
        },
    },
    response::{IntoResponse, Response},
};
use url::Url;

const MEHS_OWN: &str = "meh-";
const PLAIN: &str = "identity";
const NEVER_THERE: [HeaderName; 13] = [
    AUTHORIZATION,
    CONNECTION,
    COOKIE,
    EXPECT,
    HOST,
    PROXY_AUTHORIZATION,
    TE,
    TRAILER,
    TRANSFER_ENCODING,
    UPGRADE,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    HeaderName::from_static("traceparent"),
];
const NEVER_BACK: [HeaderName; 9] = [
    CONNECTION,
    PROXY_AUTHENTICATE,
    SET_COOKIE,
    TRAILER,
    TRANSFER_ENCODING,
    UPGRADE,
    HeaderName::from_static("alt-svc"),
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("strict-transport-security"),
];

pub struct RealOne {
    headers: Vec<(HeaderName, HeaderValue)>,
    hides: Replacing,
}

fn without(headers: &HeaderMap, never: &[HeaderName]) -> HeaderMap {
    let mut left = headers.clone();
    let named = headers.get_all(CONNECTION).iter();
    let named = named.filter_map(|value| value.to_str().ok());
    for name in named.flat_map(|names| names.split(',')) {
        left.remove(name.trim());
    }
    never.iter().for_each(|name| drop(left.remove(name)));
    let mehs = left
        .keys()
        .filter(|name| name.as_str().starts_with(MEHS_OWN));
    let mehs: Vec<_> = mehs.cloned().collect();
    mehs.iter().for_each(|name| drop(left.remove(name)));
    left
}

pub fn is_plain(headers: &HeaderMap) -> bool {
    let mut all = headers.get_all(CONTENT_ENCODING).iter();
    all.all(|it| it.as_bytes().eq_ignore_ascii_case(PLAIN.as_bytes()))
}

pub fn passed_on_if_any(body: Body, moved: &Moved) -> Option<reqwest::Body> {
    let has_a_body = !axum::body::HttpBody::is_end_stream(&body);
    has_a_body.then(|| {
        let body = passed_on(body.into_data_stream(), Replacing::default(), moved.clone());
        reqwest::Body::wrap_stream(body.into_data_stream())
    })
}

pub struct Asks<'a> {
    pub method: Method,
    pub at: &'a Url,
    pub headers: &'a HeaderMap,
    pub body: Option<reqwest::Body>,
    pub to_switch_to: Option<HeaderValue>,
}

impl RealOne {
    pub fn new(
        headers: impl IntoIterator<Item = (HeaderName, String)>,
        secrets: impl IntoIterator<Item = String>,
    ) -> Option<Self> {
        let as_a_secret = |(name, value): (HeaderName, String)| {
            let mut value = HeaderValue::from_str(&value).ok()?;
            value.set_sensitive(true);
            Some((name, value))
        };
        let headers = headers.into_iter().map(as_a_secret);
        Some(Self {
            headers: headers.collect::<Option<_>>()?,
            hides: Replacing::secrets(secrets),
        })
    }

    pub async fn sends(
        &self,
        http: &reqwest::Client,
        asks: Asks<'_>,
    ) -> Result<reqwest::Response, String> {
        let mut headers = without(asks.headers, &NEVER_THERE);
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static(PLAIN));
        for (name, value) in &self.headers {
            headers.insert(name, value.clone());
        }
        if let Some(protocol) = asks.to_switch_to {
            headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(UPGRADE, protocol);
        }
        let mut ask = http.request(asks.method, asks.at.clone()).headers(headers);
        if let Some(body) = asks.body {
            ask = ask.body(body);
        }
        let host = asks.at.host_str().unwrap_or_default();
        ask.send().await.map_err(|error| {
            let error = error.without_url();
            tracing::warn!("exception.message" = %error, "couldn't pass on a request with a sign-in");
            format!("couldn't reach {host}")
        })
    }

    pub fn back_headers(&self, answer: &reqwest::Response) -> HeaderMap {
        let mut headers = without(answer.headers(), &NEVER_BACK);
        for value in headers.values_mut() {
            if let Ok(clean) = HeaderValue::from_bytes(&self.hides.whole(value.as_bytes())) {
                *value = clean;
            }
        }
        headers
    }

    pub fn back(
        self,
        answer: reqwest::Response,
        ends: impl Future<Output = String> + Send + 'static,
        moved: Moved,
    ) -> Response {
        let (status, headers) = (answer.status(), self.back_headers(&answer));
        let body = until(ends, passed_on(answer.bytes_stream(), self.hides, moved));
        (status, headers, body).into_response()
    }
}
