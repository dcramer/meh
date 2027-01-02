use super::{
    account::{changed_meanwhile, refused, that_is_on},
    permissions::record_host_idempotent,
    sign_ins,
};
use crate::{Gateway, Keep, Result, View, While};
use meh_artifact_bundle::{MAX_GZIPPED_BUNDLE_BYTES, gzip_bytes};
use meh_daemon_common::mcp::{Hidden, Token};
use meh_extensions::HttpAsk;
use meh_link::{
    address::{self, LARGEST_ANSWER, is_usual},
    scoped_http::{OriginBoundClient, ScopedHttpClient},
    shared::ToolOwner,
};
use meh_proto::extension::ExtensionId;
use reqwest::{
    Method, RequestBuilder, Response, StatusCode,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tokio::time::timeout;
use url::Url;

const TIMEOUT: Duration = Duration::from_secs(30);
const ALLOWED_HEADERS: [&str; 4] = ["authorization", "content-type", "accept", "idempotency-key"];
const IDEMPOTENCY_KEY: &str = "idempotency-key";
const IS_IDEMPOTENT: &str = "x-meh-idempotent";

type Said<T> = std::result::Result<T, String>;
pub type Bundles = Mutex<BTreeMap<String, Vec<u8>>>;

#[derive(Clone)]
pub struct ExtensionHttp {
    gateway: Gateway,
    extension: String,
    hosts: Vec<String>,
    drawn_for: Option<String>,
}

pub struct PreparedRequest {
    host: String,
    request: RequestBuilder,
    is_write: bool,
    has_idempotency_key: bool,
    http: ScopedHttpClient,
    signed: Option<Signed>,
}

struct Signed {
    extension: ExtensionId,
    keyed: OriginBoundClient,
    token: Token,
}

impl Signed {
    fn is_answered(&self, gateway: &Gateway, status: StatusCode) {
        sign_ins::answered(gateway, self.extension.into(), &self.token.value, status);
    }
}

pub struct Answered {
    pub status: u16,
    pub response: Value,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendFailure {
    NeverArrived,
    Lost,
    TimedOut,
    Redirected(StatusCode),
    ServerError(StatusCode),
    Unread {
        why: String,
        status: StatusCode,
        is_idempotent: bool,
    },
}

impl SendFailure {
    pub fn words(&self, host: &str) -> String {
        match self {
            Self::NeverArrived => format!("couldn't reach {host}"),
            Self::Lost => format!("lost the connection to {host}"),
            Self::TimedOut => format!("{host} took too long"),
            Self::Redirected(status) => {
                format!("{host} tried to redirect ({})", status.as_u16())
            }
            Self::ServerError(status) => format!("{host} returned HTTP {}", status.as_u16()),
            Self::Unread { why, .. } => why.clone(),
        }
    }

    pub fn did_nothing(&self) -> bool {
        match self {
            Self::NeverArrived | Self::Redirected(_) => true,
            Self::Lost | Self::TimedOut | Self::ServerError(_) => false,
            Self::Unread { status, .. } => status.is_client_error(),
        }
    }
}

fn method_of(name: &str) -> Said<Method> {
    match name.to_ascii_uppercase().as_str() {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "PATCH" => Ok(Method::PATCH),
        "DELETE" => Ok(Method::DELETE),
        other => Err(format!("unsupported HTTP method: {other}")),
    }
}

fn headers_of(asked: BTreeMap<String, String>) -> Said<HeaderMap> {
    let mut all = HeaderMap::new();
    for (key, value) in asked {
        let lower = key.to_ascii_lowercase();
        if !ALLOWED_HEADERS.contains(&lower.as_str()) && !lower.starts_with("x-") {
            return Err(format!("header {key:?} isn't allowed"));
        }
        let name = HeaderName::from_bytes(lower.as_bytes())
            .map_err(|_| format!("invalid header name: {key}"))?;
        let value =
            HeaderValue::from_str(&value).map_err(|_| format!("invalid header value for {key}"))?;
        all.append(name, value);
    }
    Ok(all)
}

fn too_large(what: &str, size: usize) -> String {
    format!("{what} is {size} bytes, exceeding the {MAX_GZIPPED_BUNDLE_BYTES}-byte upload limit")
}

async fn body_of(
    (body, handle, compress): (Option<Value>, Option<String>, Option<String>),
    bundles: &Bundles,
) -> Said<Option<(Vec<u8>, &'static str)>> {
    if let Some(mode) = compress.as_ref().filter(|mode| *mode != "gzip") {
        return Err(format!("unsupported compression: {mode}"));
    }
    let payload = match (handle, body) {
        (Some(handle), _) => {
            let bytes = bundles.lock().unwrap().get(&handle).cloned();
            let bytes = bytes.ok_or_else(|| format!("unknown artifact bundle handle: {handle}"))?;
            Some((bytes, "text/html; charset=utf-8"))
        }
        (None, Some(Value::String(text))) => Some((text.into_bytes(), "text/plain; charset=utf-8")),
        (None, Some(other)) => Some((other.to_string().into_bytes(), "application/json")),
        (None, None) => None,
    };
    let Some((raw, kind)) = payload else {
        return Ok(None);
    };
    let (bytes, what, kind) = match compress {
        Some(_) => {
            let zipped = meh_telemetry::blocking(move || gzip_bytes(&raw))
                .await
                .map_err(|error| error.to_string())??;
            (zipped, "compressed payload", "application/octet-stream")
        }
        None => (raw, "payload", kind),
    };
    match bytes.len() > MAX_GZIPPED_BUNDLE_BYTES {
        true => Err(too_large(what, bytes.len())),
        false => Ok(Some((bytes, kind))),
    }
}

impl ExtensionHttp {
    pub fn new(
        gateway: Gateway,
        extension: String,
        hosts: Vec<String>,
        drawn_for: Option<String>,
    ) -> Self {
        Self {
            gateway,
            extension,
            hosts,
            drawn_for,
        }
    }

    fn signs(&self, view: &View, http: &ScopedHttpClient, at: &Url) -> Result<Option<Signed>> {
        view.still_works()?;
        let settings = &view.index().state;
        let Ok(extension) = self.extension.parse::<ExtensionId>() else {
            return Ok(None);
        };
        let ours = that_is_on(settings, extension)?;
        let host = at.host_str().unwrap_or_default();
        let account = ours.account.as_ref();
        let word = account.and_then(|account| account.word_for(host));
        let Some(word) = word.filter(|_| ours.resource_host() == Some(host)) else {
            return Ok(None);
        };
        if settings.resource_sign_in(extension) != self.drawn_for {
            return Err(changed_meanwhile());
        }
        if self.drawn_for.is_none() {
            return Ok(None);
        }
        let value = sign_ins::token(settings, view.secrets(), ToolOwner::Extension(extension));
        let token = Token {
            word: word.to_owned(),
            value: value.ok_or_else(|| refused("sign in again"))?,
        };
        let keyed = http.with(at, [(AUTHORIZATION, token.header())]);
        Ok(Some(Signed {
            extension,
            keyed: keyed.map_err(|_| refused("sign in again"))?,
            token,
        }))
    }

    async fn client_and_sign_in(&self, at: &Url) -> Result<(ScopedHttpClient, Option<Signed>)> {
        if let (Some(_), Ok(id)) = (&self.drawn_for, self.extension.parse::<ExtensionId>()) {
            sign_ins::until_renewed(&self.gateway, id.into()).await;
        }
        self.gateway.with(|core| {
            let view = core.view();
            let http = sign_ins::guarded(&view).map_err(refused)?;
            let signed = self.signs(&view, &http, at)?;
            Ok((http, signed))
        })
    }

    pub async fn prepare(&self, ask: HttpAsk, bundles: &Bundles) -> Said<PreparedRequest> {
        let HttpAsk::Http {
            method,
            url,
            headers,
            body,
            body_handle,
            compress,
        } = ask;
        let method = method_of(&method)?;
        let at = address::read(&url)?;
        let host = at.host_str().unwrap_or_default().to_owned();
        if !is_usual(&at) || !self.hosts.contains(&host) {
            return Err(format!("{host} isn't in this extension's declared hosts"));
        }
        let mut headers = headers_of(headers)?;
        let has_key = headers.get(IDEMPOTENCY_KEY);
        let has_idempotency_key =
            has_key.is_some_and(|key| !key.as_bytes().trim_ascii().is_empty());
        let payload = body_of((body, body_handle, compress), bundles).await?;
        let (http, signed) = self
            .client_and_sign_in(&at)
            .await
            .map_err(|error| error.to_string())?;
        let is_write = method != Method::GET;
        let has_idempotency_key = has_idempotency_key && method == Method::POST;
        let mut request = http.client().request(method, at);
        if let Some((bytes, kind)) = payload {
            let kind = HeaderValue::from_static(kind);
            headers.entry(CONTENT_TYPE).or_insert(kind);
            request = request.body(bytes);
        }
        Ok(PreparedRequest {
            host,
            request: request.headers(headers),
            is_write,
            has_idempotency_key,
            http,
            signed,
        })
    }

    pub async fn post_to_resource(&self, url: &str, body: Vec<u8>) -> Result<Response> {
        let at = address::read(url).map_err(refused)?;
        let host = at.host_str().unwrap_or_default().to_owned();
        let (http, signed) = self.client_and_sign_in(&at).await?;
        let signed = signed.ok_or_else(|| refused("sign in again"))?;
        let request = http.client().post(at).body(body);
        let request = request.header(CONTENT_TYPE, "application/json");
        let failed = |failure: SendFailure| refused(failure.words(&host));
        let sent = timeout(TIMEOUT, signed.keyed.sends(request)).await;
        let response = match sent {
            Ok(Ok(response)) => response,
            Ok(Err(_)) => return Err(failed(SendFailure::NeverArrived)),
            Err(_) => return Err(failed(SendFailure::TimedOut)),
        };
        signed.is_answered(&self.gateway, response.status());
        Ok(response)
    }

    fn remembers_its_idempotent(&self, host: &str) {
        let kept = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                record_host_idempotent(step, host)
            })
        });
        if let Err(error) = kept {
            meh_telemetry::report!(error, "couldn't keep that a host is idempotent");
        }
    }

    pub async fn send(
        &self,
        prepared: PreparedRequest,
    ) -> std::result::Result<Answered, SendFailure> {
        let PreparedRequest {
            host,
            request,
            is_write,
            has_idempotency_key,
            http,
            signed,
        } = prepared;
        let sends = async {
            match &signed {
                Some(signed) => signed.keyed.sends(request).await,
                None => {
                    let request = request.build()?;
                    Ok(http.client().execute(request).await?)
                }
            }
        };
        let response = match timeout(TIMEOUT, sends).await {
            Ok(Ok(response)) => response,
            Ok(Err(error)) if error.is_connect() || !is_write => {
                return Err(SendFailure::NeverArrived);
            }
            Ok(Err(_)) => return Err(SendFailure::Lost),
            Err(_) => return Err(SendFailure::TimedOut),
        };
        let status = response.status();
        if let Some(signed) = &signed {
            signed.is_answered(&self.gateway, status);
        }
        let headers: BTreeMap<String, String> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
            })
            .collect();
        let says_so = headers
            .get(IS_IDEMPOTENT)
            .is_some_and(|its| its.trim() == "1");
        let is_idempotent = has_idempotency_key && status.is_success() && says_so;
        if is_idempotent {
            self.remembers_its_idempotent(&host);
        }
        if status.is_redirection() {
            return Err(SendFailure::Redirected(status));
        }
        if status.is_server_error() {
            return Err(SendFailure::ServerError(status));
        }
        let bytes = read_bounded(response, &host)
            .await
            .map_err(|why| SendFailure::Unread {
                why,
                status,
                is_idempotent,
            })?;
        let json = serde_json::from_slice::<Value>(&bytes).ok();
        let text = (json.is_none() && !bytes.is_empty())
            .then(|| String::from_utf8_lossy(&bytes).into_owned());
        let mut response = json!({
            "status": status.as_u16(),
            "headers": headers,
            "json": json,
            "text": text,
        });
        if let Some(signed) = &signed {
            Hidden::new([], Some(&signed.token)).leave(&mut response);
        }
        Ok(Answered {
            status: status.as_u16(),
            response,
        })
    }
}

impl PreparedRequest {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn is_write(&self) -> bool {
        self.is_write
    }
}

async fn read_bounded(mut response: Response, host: &str) -> Said<Vec<u8>> {
    let mut all = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| format!("lost the connection to {host}"))?
    {
        if all.len() + chunk.len() > LARGEST_ANSWER {
            return Err(address::answered_more_than(host, LARGEST_ANSWER));
        }
        all.extend_from_slice(&chunk);
    }
    Ok(all)
}

#[cfg(test)]
mod tests;
