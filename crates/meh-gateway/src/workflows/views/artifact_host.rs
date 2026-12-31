use super::context::{Given, Of};
use crate::{
    Gateway, Keep, Result,
    components::{
        artifacts,
        views::{self, Receipt},
    },
    shared::{access::Caller, sign_ins},
};
use meh_artifact_bundle::{MAX_GZIPPED_BUNDLE_BYTES, gzip_bytes};
use meh_extensions::{ActionFeedback, HttpAsk};
use meh_link::{
    address::{self, LARGEST_ANSWER, is_usual},
    api::views::Did,
};
use meh_proto::{
    extension::fits,
    id::{ArtifactId, ClickId},
    ui::html_page::NO_USER_ACTIVATION,
};
use reqwest::{
    Method, StatusCode,
    header::{HeaderName, HeaderValue},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tokio::time::timeout;

const STOPPED: &str = "it was stopped before anyone knew";
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const ALLOWED_HEADERS: [&str; 4] = ["authorization", "content-type", "accept", "idempotency-key"];

type Said<T> = std::result::Result<T, String>;

#[derive(Default)]
struct SoFar {
    has_sent_http: bool,
    has_done_one: bool,
    may_have: Option<String>,
    saved: Option<Option<Value>>,
}

pub struct InArtifact {
    pub gateway: Gateway,
    pub caller: Caller,
    pub artifact: ArtifactId,
    pub extension: String,
    pub hosts: Vec<String>,
    pub click: ClickId,
    pub receipt: Receipt,
    pub user_activation: bool,
    so_far: Mutex<SoFar>,
}

impl InArtifact {
    pub fn new(
        (gateway, caller): (Gateway, Caller),
        (artifact, extension, hosts): (ArtifactId, String, Vec<String>),
        (click, receipt, user_activation): (ClickId, Receipt, bool),
    ) -> Self {
        Self {
            gateway,
            caller,
            artifact,
            extension,
            hosts,
            click,
            receipt,
            user_activation,
            so_far: Mutex::default(),
        }
    }

    pub fn save(&self, keep: Value) -> Said<Value> {
        let next = (!keep.is_null()).then_some(keep);
        if let Some(ref val) = next
            && !fits(val)
        {
            return Err("that's more than an extension can keep about an artifact".to_owned());
        }
        let mut so_far = self.so_far.lock().unwrap();
        so_far.saved = Some(next);
        so_far.has_done_one = true;
        Ok(Value::Null)
    }

    pub fn take_saved(&self) -> Option<Option<Value>> {
        self.so_far.lock().unwrap().saved.take()
    }

    fn persist_pending_receipt(&self) -> Said<()> {
        {
            let mut so_far = self.so_far.lock().unwrap();
            if so_far.has_sent_http {
                so_far.may_have = Some(STOPPED.to_owned());
                return Ok(());
            }
        }
        let its = self.receipt.clone();
        let kept = self.gateway.with(|core| {
            core.act(&self.caller, Keep::ForSure, |step| {
                views::keeps(step, self.click, its)
            })
        });
        kept.map_err(|error| error.to_string())?;
        let mut so_far = self.so_far.lock().unwrap();
        so_far.has_sent_http = true;
        so_far.may_have = Some(STOPPED.to_owned());
        Ok(())
    }

    pub async fn http(
        &self,
        ask: HttpAsk,
        bundles: &Mutex<BTreeMap<String, Vec<u8>>>,
    ) -> Said<Value> {
        if !self.user_activation {
            return Err(NO_USER_ACTIVATION.to_owned());
        }
        let HttpAsk::Http {
            method,
            url,
            headers,
            body,
            body_handle,
            compress,
        } = ask;

        let req_method = match method.to_ascii_uppercase().as_str() {
            "GET" => Method::GET,
            "POST" => Method::POST,
            "PUT" => Method::PUT,
            "PATCH" => Method::PATCH,
            "DELETE" => Method::DELETE,
            other => return Err(format!("unsupported HTTP method: {other}")),
        };

        let at = address::read(&url)?;
        let host = at.host_str().unwrap_or_default().to_owned();
        if !is_usual(&at) || !self.hosts.iter().any(|allowed| allowed == &host) {
            return Err(format!("{host} isn't in this extension's declared hosts"));
        }

        let mut req_headers = Vec::new();
        let mut has_content_type = false;
        let mut has_idempotency_key = false;
        for (k, v) in headers {
            let lower = k.to_ascii_lowercase();
            let allowed = ALLOWED_HEADERS.contains(&lower.as_str()) || lower.starts_with("x-");
            if !allowed {
                return Err(format!("header {k:?} isn't allowed"));
            }
            if lower == "content-type" {
                has_content_type = true;
            }
            if lower == "idempotency-key" && !v.trim().is_empty() {
                has_idempotency_key = true;
            }
            let name = HeaderName::from_bytes(lower.as_bytes())
                .map_err(|_| format!("invalid header name: {k}"))?;
            let val =
                HeaderValue::from_str(&v).map_err(|_| format!("invalid header value for {k}"))?;
            req_headers.push((name, val));
        }

        let mut payload: Option<Vec<u8>> = None;
        let mut default_ct: Option<&'static str> = None;
        if let Some(handle) = body_handle {
            let bytes = bundles
                .lock()
                .unwrap()
                .get(&handle)
                .cloned()
                .ok_or_else(|| format!("unknown artifact bundle handle: {handle}"))?;
            payload = Some(bytes);
            default_ct = Some("text/html; charset=utf-8");
        } else if let Some(val) = body {
            match val {
                Value::String(text) => {
                    payload = Some(text.into_bytes());
                    default_ct = Some("text/plain; charset=utf-8");
                }
                other => {
                    payload = Some(other.to_string().into_bytes());
                    default_ct = Some("application/json");
                }
            }
        }

        if let Some(mode) = compress {
            if mode != "gzip" {
                return Err(format!("unsupported compression: {mode}"));
            }
            if let Some(raw) = payload {
                let gz = meh_telemetry::blocking(move || gzip_bytes(&raw))
                    .await
                    .map_err(|err| err.to_string())??;
                if gz.len() > MAX_GZIPPED_BUNDLE_BYTES {
                    return Err(format!(
                        "compressed payload is {} bytes, exceeding the {}-byte upload limit",
                        gz.len(),
                        MAX_GZIPPED_BUNDLE_BYTES
                    ));
                }
                payload = Some(gz);
                default_ct = Some("application/octet-stream");
            }
        } else if let Some(ref raw) = payload
            && raw.len() > MAX_GZIPPED_BUNDLE_BYTES
        {
            return Err(format!(
                "payload is {} bytes, exceeding the {}-byte upload limit",
                raw.len(),
                MAX_GZIPPED_BUNDLE_BYTES
            ));
        }

        let http = self
            .gateway
            .with(|core| sign_ins::guarded(&core.view()))
            .map_err(str::to_owned)?;

        let is_write = req_method != Method::GET;
        if is_write {
            self.persist_pending_receipt()?;
        }

        let mut builder = http.client().request(req_method.clone(), at.clone());
        for (name, val) in req_headers {
            builder = builder.header(name, val);
        }
        if !has_content_type && let Some(ct) = default_ct {
            builder = builder.header("content-type", ct);
        }
        if let Some(bytes) = payload {
            builder = builder.body(bytes);
        }

        let sent = timeout(HTTP_TIMEOUT, builder.send()).await;
        let response = match sent {
            Ok(Ok(resp)) => resp,
            Ok(Err(error)) => {
                let never_arrived = error.is_connect() || !is_write;
                let mut so_far = self.so_far.lock().unwrap();
                if never_arrived {
                    so_far.may_have = None;
                    return Err(format!("couldn't reach {host}"));
                }
                let why = format!("lost the connection to {host}");
                so_far.may_have = Some(why.clone());
                return Err(why);
            }
            Err(_) => {
                let why = format!("{host} took too long");
                if is_write {
                    self.so_far.lock().unwrap().may_have = Some(why.clone());
                }
                return Err(why);
            }
        };

        let status = response.status();
        let resp_headers: BTreeMap<String, String> = response
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                let val = v.to_str().ok()?;
                Some((k.as_str().to_ascii_lowercase(), val.to_owned()))
            })
            .collect();
        if req_method == Method::POST
            && has_idempotency_key
            && status.is_success()
            && resp_headers
                .get("x-meh-idempotent")
                .is_some_and(|v| v.trim() == "1")
        {
            let _ = self.gateway.with(|core| {
                core.save(crate::While::ItsTheGateway, Keep::ForSure, |step| {
                    crate::shared::permissions::record_host_idempotent(step, &host)
                })
            });
        }
        if status.is_redirection() {
            let mut so_far = self.so_far.lock().unwrap();
            so_far.may_have = None;
            return Err(format!("{host} tried to redirect ({})", status.as_u16()));
        }
        if status.is_server_error() {
            let why = format!("{host} answered {}", status.as_u16());
            if is_write {
                self.so_far.lock().unwrap().may_have = Some(why.clone());
            }
            return Err(why);
        }

        let body_bytes = read_bounded(response, &host).await;
        let mut so_far = self.so_far.lock().unwrap();
        so_far.may_have = None;
        let bytes = match body_bytes {
            Ok(bytes) => bytes,
            Err(why) => {
                if is_write {
                    so_far.may_have = Some(why.clone());
                }
                return Err(why);
            }
        };
        if status.is_success() && is_write {
            so_far.has_done_one = true;
        }

        let parsed_json = if bytes.is_empty() {
            None
        } else {
            serde_json::from_slice::<Value>(&bytes).ok()
        };
        let text = if parsed_json.is_none() && !bytes.is_empty() {
            Some(String::from_utf8_lossy(&bytes).into_owned())
        } else {
            None
        };
        Ok(json!({
            "status": status.as_u16(),
            "headers": resp_headers,
            "json": parsed_json,
            "text": text,
        }))
    }

    pub fn finalize(&self, given: &Given, ran: Said<ActionFeedback>) -> Result<Did> {
        let saved = self.take_saved();
        let (may_have, has_done_one) = {
            let so_far = self.so_far.lock().unwrap();
            (so_far.may_have.clone(), so_far.has_done_one)
        };
        let is_still = || {
            self.gateway
                .with(|core| given.is_still(&core.view(), Of::Artifact(self.artifact)))
        };
        let did = match (may_have, ran) {
            (Some(why), _) => Did::MayHaveWorked { why },
            (None, _) if !has_done_one && !is_still() => Did::Changed,
            (None, Ok(feedback))
                if has_done_one || feedback.copy.is_some() || feedback.toast.is_some() =>
            {
                Did::Done {
                    thread: None,
                    says: feedback.toast,
                    copy: feedback.copy,
                    but: None,
                    nothing: false,
                }
            }
            (None, Ok(_)) => Did::DID_NOTHING,
            (None, Err(why)) if has_done_one => Did::Done {
                thread: None,
                says: None,
                copy: None,
                but: Some(why),
                nothing: false,
            },
            (None, Err(why)) => Did::Refused { why },
        };

        if let Some(note) = saved {
            self.gateway.with(|core| {
                core.act(&self.caller, Keep::ForSure, |step| {
                    artifacts::save_extension_note(
                        step,
                        self.artifact,
                        &self.extension,
                        note.as_ref(),
                    )
                })
            })?;
        }
        Ok(did)
    }
}

async fn read_bounded(mut resp: reqwest::Response, host: &str) -> Said<Vec<u8>> {
    if resp.status() == StatusCode::NO_CONTENT {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| format!("lost the connection to {host}"))?
    {
        if out.len() + chunk.len() > LARGEST_ANSWER {
            return Err(address::answered_more_than(host, LARGEST_ANSWER));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
