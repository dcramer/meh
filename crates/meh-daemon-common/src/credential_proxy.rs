use crate::http_stream::{ActivityTracker, StreamRewriter, cancel_on, rewrite_stream};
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
use meh_link::scoped_http::{OriginBoundClient, ScopedHttpClient};
use url::Url;

const INTERNAL_HEADER_PREFIX: &str = "meh-";
const IDENTITY_ENCODING: &str = "identity";
const STRIPPED_REQUEST_HEADERS: [HeaderName; 13] = [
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
const STRIPPED_RESPONSE_HEADERS: [HeaderName; 9] = [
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

pub struct CredentialProxy<'a> {
    sender: &'a ScopedHttpClient,
    url: &'a Url,
    keyed: OriginBoundClient,
    redactor: StreamRewriter,
}

fn strip_headers(headers: &HeaderMap, stripped: &[HeaderName]) -> HeaderMap {
    let mut filtered = headers.clone();
    let connection_headers = headers.get_all(CONNECTION).iter();
    let connection_headers = connection_headers.filter_map(|value| value.to_str().ok());
    for name in connection_headers.flat_map(|names| names.split(',')) {
        filtered.remove(name.trim());
    }
    stripped.iter().for_each(|name| drop(filtered.remove(name)));
    let internal = filtered
        .keys()
        .filter(|name| name.as_str().starts_with(INTERNAL_HEADER_PREFIX));
    let internal: Vec<_> = internal.cloned().collect();
    internal.iter().for_each(|name| drop(filtered.remove(name)));
    filtered
}

pub fn is_uncompressed(headers: &HeaderMap) -> bool {
    let mut encodings = headers.get_all(CONTENT_ENCODING).iter();
    encodings.all(|it| {
        it.as_bytes()
            .eq_ignore_ascii_case(IDENTITY_ENCODING.as_bytes())
    })
}

pub fn track_request_body(body: Body, activity: &ActivityTracker) -> Option<reqwest::Body> {
    let has_body = !axum::body::HttpBody::is_end_stream(&body);
    has_body.then(|| {
        let body = rewrite_stream(
            body.into_data_stream(),
            StreamRewriter::default(),
            activity.clone(),
        );
        reqwest::Body::wrap_stream(body.into_data_stream())
    })
}

pub struct ProxyRequest<'a> {
    pub method: Method,
    pub headers: &'a HeaderMap,
    pub body: Option<reqwest::Body>,
    pub upgrade_protocol: Option<HeaderValue>,
}

impl<'a> CredentialProxy<'a> {
    pub fn new(
        sender: &'a ScopedHttpClient,
        url: &'a Url,
        headers: impl IntoIterator<Item = (HeaderName, String)>,
        secrets: impl IntoIterator<Item = String>,
    ) -> Option<Self> {
        Some(Self {
            keyed: sender.with(url, headers).ok()?,
            sender,
            url,
            redactor: StreamRewriter::redact_secrets(secrets),
        })
    }

    pub async fn forward(&self, request: ProxyRequest<'_>) -> Result<reqwest::Response, String> {
        let mut headers = strip_headers(request.headers, &STRIPPED_REQUEST_HEADERS);
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static(IDENTITY_ENCODING));
        if let Some(protocol) = request.upgrade_protocol {
            headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(UPGRADE, protocol);
        }
        let http = self.sender.client();
        let mut req = http
            .request(request.method, self.url.clone())
            .headers(headers);
        if let Some(body) = request.body {
            req = req.body(body);
        }
        let host = self.url.host_str().unwrap_or_default();
        self.keyed.sends(req).await.map_err(|error| {
            let error = error.without_url();
            tracing::warn!("exception.message" = %error, "couldn't pass on a request with a sign-in");
            format!("couldn't reach {host}")
        })
    }

    pub fn sanitize_response_headers(&self, response: &reqwest::Response) -> HeaderMap {
        let mut headers = strip_headers(response.headers(), &STRIPPED_RESPONSE_HEADERS);
        for value in headers.values_mut() {
            if let Ok(clean) = HeaderValue::from_bytes(&self.redactor.rewrite_all(value.as_bytes()))
            {
                *value = clean;
            }
        }
        headers
    }

    pub fn stream_response(
        self,
        response: reqwest::Response,
        cancel: impl Future<Output = String> + Send + 'static,
        activity: ActivityTracker,
    ) -> Response {
        let (status, headers) = (response.status(), self.sanitize_response_headers(&response));
        let body = cancel_on(
            cancel,
            rewrite_stream(response.bytes_stream(), self.redactor, activity),
        );
        (status, headers, body).into_response()
    }
}
