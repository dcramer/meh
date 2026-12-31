use crate::{
    Gateway, Keep, Result, While,
    components::artifacts,
    shared::{
        account,
        permissions::{
            Approval, delete_tool_receipt, host_supports_idempotency, record_host_idempotent,
            save_tool_receipt_may_have_worked, save_tool_receipt_started,
        },
        sign_ins,
    },
};
use meh_artifact_bundle::{
    BundleOptions, BundleTarget, MAX_GZIPPED_BUNDLE_BYTES, bundle_standalone, gzip_bytes,
};
use meh_extensions::{Ask, HttpAsk, OfArtifact};
use meh_link::address::{self, LARGEST_ANSWER, is_usual};
use meh_proto::{
    artifact::{ArtifactSummary, ArtifactVersion, validate_rel_path},
    extension::fits,
    id::{ArtifactId, PermissionId},
};
use reqwest::{
    Method, StatusCode,
    header::{HeaderName, HeaderValue},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tokio::time::timeout;

use super::action::ExtensionToolAction;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ARTIFACT_READ_BYTES: usize = 256 * 1024;
const MAX_BUNDLES_PER_CALL: usize = 4;
const ALLOWED_HEADERS: [&str; 4] = ["authorization", "content-type", "accept", "idempotency-key"];
pub const OFFICIAL_PUBLIC_ARTIFACTS_HOST: &str = "mehusercontent.com";

type Said<T> = std::result::Result<T, String>;

#[derive(Clone, Debug)]
pub struct ArtifactSnapshot {
    pub summary: ArtifactSummary,
    pub version: ArtifactVersion,
    pub files: BTreeMap<String, Vec<u8>>,
    pub state: Value,
    pub saved: Option<Value>,
}

pub fn load_live_snapshot(
    gateway: &Gateway,
    artifact: ArtifactId,
    extension_id: &str,
) -> Result<ArtifactSnapshot> {
    let blobs = gateway.with(|core| core.view().mine::<artifacts::State>().blobs().clone());
    let _gc = blobs.hold_gc();
    let (summary, version, state, saved) = gateway.with(|core| {
        core.view().read(|db| {
            Ok((|| -> Result<_> {
                let summary = artifacts::load_summary(db, artifact)?;
                let version = artifacts::load_version(db, artifact, summary.latest_version)?;
                let (_, _, state) = artifacts::load_state(db, artifact)?;
                let saved = artifacts::load_extension_note(db, artifact, extension_id)?;
                Ok((summary, version, state, saved))
            })())
        })?
    })?;
    let mut files = BTreeMap::new();
    for (path, meta) in &version.files {
        let raw = blobs
            .get(&meta.hash)?
            .ok_or_else(|| account::refused(format!("blob missing for {path}")))?;
        files.insert(path.clone(), raw);
    }
    Ok(ArtifactSnapshot {
        summary,
        version,
        files,
        state,
        saved,
    })
}

fn answer_snapshot_read(
    snapshot: &ArtifactSnapshot,
    bundles: &Mutex<BTreeMap<String, Vec<u8>>>,
    ask: OfArtifact,
) -> Said<Value> {
    match ask {
        OfArtifact::ArtifactFiles => {
            let listed: Vec<_> = snapshot
                .version
                .files
                .iter()
                .map(|(path, meta)| {
                    json!({
                        "path": path,
                        "mime": meta.mime,
                        "bytes": meta.bytes,
                    })
                })
                .collect();
            Ok(json!(listed))
        }
        OfArtifact::ArtifactRead { path } => {
            let clean = validate_rel_path(&path)?;
            let meta = snapshot
                .version
                .files
                .get(&clean)
                .ok_or_else(|| format!("{clean} isn't there"))?;
            if meta.bytes as usize > MAX_ARTIFACT_READ_BYTES {
                return Ok(json!({ "too_big": true }));
            }
            let raw = snapshot
                .files
                .get(&clean)
                .ok_or_else(|| format!("{clean} isn't there"))?;
            match String::from_utf8(raw.clone()) {
                Ok(text) => Ok(json!({ "text": text })),
                Err(_) => Ok(json!({ "not_text": true })),
            }
        }
        OfArtifact::ArtifactState => Ok(snapshot.state.clone()),
        OfArtifact::ArtifactBundle { include_state } => {
            if bundles.lock().unwrap().len() >= MAX_BUNDLES_PER_CALL {
                return Err(format!(
                    "a tool can bundle at most {MAX_BUNDLES_PER_CALL} artifacts per call"
                ));
            }
            let bundled = bundle_standalone(&BundleOptions {
                summary: &snapshot.summary,
                files: &snapshot.files,
                include_state: include_state.then_some(&snapshot.state),
                target: BundleTarget::Public,
            })?;
            let mut cache = bundles.lock().unwrap();
            if cache.len() >= MAX_BUNDLES_PER_CALL {
                return Err(format!(
                    "a tool can bundle at most {MAX_BUNDLES_PER_CALL} artifacts per call"
                ));
            }
            let handle = format!("bundle-{}", cache.len() + 1);
            cache.insert(handle.clone(), bundled.html.into_bytes());
            Ok(json!({
                "handle": handle,
                "bytes": bundled.bytes,
                "sha256": bundled.sha256,
                "warnings": bundled.warnings,
            }))
        }
        OfArtifact::ArtifactSave { .. } => {
            Err("this call is read-only and can't save artifact data".to_owned())
        }
    }
}

pub struct ReadOnlyToolHost {
    snapshot: Option<ArtifactSnapshot>,
    bundles: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl ReadOnlyToolHost {
    pub fn new(snapshot: Option<ArtifactSnapshot>) -> Self {
        Self {
            snapshot,
            bundles: Mutex::default(),
        }
    }

    pub async fn answer(&self, ask: Ask) -> Said<Value> {
        match ask {
            Ask::Artifact(OfArtifact::ArtifactSave { .. }) => {
                Err("describe is read-only and can't save".to_owned())
            }
            Ask::Artifact(of) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                answer_snapshot_read(snapshot, &self.bundles, of)
            }
            Ask::Http(_) => Err("describe is read-only and can't make HTTP requests".to_owned()),
            _ => Err("this tool can't ask for that".to_owned()),
        }
    }
}

pub struct AutoToolHost {
    gateway: Gateway,
    extension_id: String,
    hosts: Vec<String>,
    snapshot: Option<ArtifactSnapshot>,
    is_sandboxed: bool,
    bundles: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl AutoToolHost {
    pub fn new(
        gateway: Gateway,
        extension_id: String,
        hosts: Vec<String>,
        snapshot: Option<ArtifactSnapshot>,
        is_sandboxed: bool,
    ) -> Self {
        Self {
            gateway,
            extension_id,
            hosts,
            snapshot,
            is_sandboxed,
            bundles: Mutex::default(),
        }
    }

    pub async fn answer(&self, ask: Ask) -> Said<Value> {
        match ask {
            Ask::Artifact(OfArtifact::ArtifactSave { keep }) => {
                if self.is_sandboxed {
                    return Err(
                        "sandboxed threads and artifacts can't save external state".to_owned()
                    );
                }
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let next = (!keep.is_null()).then_some(keep);
                if let Some(ref val) = next
                    && !fits(val)
                {
                    return Err(
                        "that's more than an extension can keep about an artifact".to_owned()
                    );
                }
                let artifact_id = snapshot.summary.id;
                let extension_id = self.extension_id.clone();
                self.gateway
                    .with(|core| {
                        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                            artifacts::save_extension_note(
                                step,
                                artifact_id,
                                &extension_id,
                                next.as_ref(),
                            )
                        })
                    })
                    .map_err(|err| err.to_string())?;
                Ok(Value::Null)
            }
            Ask::Artifact(of) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                answer_snapshot_read(snapshot, &self.bundles, of)
            }
            Ask::Http(http_ask) => {
                if self.is_sandboxed {
                    return Err(
                        "sandboxed threads and artifacts can't make external network requests"
                            .to_owned(),
                    );
                }
                execute_http(&self.gateway, &self.hosts, http_ask, &self.bundles, None)
                    .await
                    .map(|out| out.response)
                    .map_err(|err| err.message)
            }
            _ => Err("this tool can't ask for that".to_owned()),
        }
    }
}

#[derive(Default)]
struct ApprovedState {
    last_http_status: Option<u16>,
    last_http_method: Option<Method>,
    last_host: Option<String>,
    may_have_worked: Option<String>,
    cleared_stale_on_404: bool,
    had_uncertain_write: bool,
}

pub struct ApprovedToolHost {
    gateway: Gateway,
    approval: Approval<ExtensionToolAction>,
    hosts: Vec<String>,
    snapshot: Option<ArtifactSnapshot>,
    bundles: Mutex<BTreeMap<String, Vec<u8>>>,
    state: Mutex<ApprovedState>,
}

impl ApprovedToolHost {
    pub fn new(
        gateway: Gateway,
        approval: Approval<ExtensionToolAction>,
        hosts: Vec<String>,
        snapshot: Option<ArtifactSnapshot>,
    ) -> Self {
        Self {
            gateway,
            approval,
            hosts,
            snapshot,
            bundles: Mutex::default(),
            state: Mutex::default(),
        }
    }

    pub fn may_have_worked(&self) -> Option<String> {
        self.state.lock().unwrap().may_have_worked.clone()
    }

    pub fn cleared_stale_on_404(&self) -> bool {
        self.state.lock().unwrap().cleared_stale_on_404
    }

    pub fn had_uncertain_write(&self) -> bool {
        self.state.lock().unwrap().had_uncertain_write
    }

    pub fn last_host(&self) -> Option<String> {
        self.state.lock().unwrap().last_host.clone()
    }

    pub fn clear_started_receipt(&self) {
        let key = self.approval.action().idempotency_key.clone();
        let by = Some(self.approval.by());
        let _ = self.gateway.with(|core| {
            core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                delete_tool_receipt(step, &key)
            })
        });
    }

    pub async fn answer(&self, ask: Ask) -> Said<Value> {
        match ask {
            Ask::Artifact(OfArtifact::ArtifactSave { keep }) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let next = (!keep.is_null()).then_some(keep);
                if let Some(ref val) = next
                    && !fits(val)
                {
                    return Err(
                        "that's more than an extension can keep about an artifact".to_owned()
                    );
                }
                let artifact_id = snapshot.summary.id;
                let extension_id = self.approval.action().extension.as_str().to_owned();
                let by = Some(self.approval.by());
                let clear_receipt_after_404 = {
                    let st = self.state.lock().unwrap();
                    next.is_none()
                        && st.last_http_status == Some(404)
                        && st.last_http_method == Some(Method::PUT)
                };
                let receipt_key = self.approval.action().idempotency_key.clone();
                let saved = self.gateway.with(|core| {
                    core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                        artifacts::save_extension_note(
                            step,
                            artifact_id,
                            &extension_id,
                            next.as_ref(),
                        )?;
                        if clear_receipt_after_404 {
                            delete_tool_receipt(step, &receipt_key)?;
                        }
                        Ok(())
                    })
                });
                saved.map_err(|err| err.to_string())?;
                if clear_receipt_after_404 {
                    let mut st = self.state.lock().unwrap();
                    st.cleared_stale_on_404 = true;
                    st.had_uncertain_write = false;
                }
                Ok(Value::Null)
            }
            Ask::Artifact(of) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let excludes_state = self
                    .approval
                    .action()
                    .target_artifact
                    .as_ref()
                    .is_some_and(|pin| !pin.include_state);
                if excludes_state {
                    match of {
                        OfArtifact::ArtifactBundle {
                            include_state: true,
                        } => {
                            return Err("this approval did not include saved state".to_owned());
                        }
                        OfArtifact::ArtifactState => {
                            return Ok(json!({}));
                        }
                        _ => {}
                    }
                }
                answer_snapshot_read(snapshot, &self.bundles, of)
            }
            Ask::Http(http_ask) => {
                let action = self.approval.action();
                let pre_write = PreWriteReceipt {
                    approval: &self.approval,
                    idempotency_key: &action.idempotency_key,
                    permission_id: self.approval.request(),
                    extension_id: action.extension.as_str(),
                    tool: &action.tool,
                    artifact_id: self.snapshot.as_ref().map(|s| s.summary.id),
                };
                let outcome = execute_http(
                    &self.gateway,
                    &self.hosts,
                    http_ask,
                    &self.bundles,
                    Some(pre_write),
                )
                .await;
                match outcome {
                    Ok(done) => {
                        let is_client_error = (400..500).contains(&done.status);
                        if is_client_error && done.method != Method::GET {
                            self.clear_started_receipt();
                        }
                        let mut st = self.state.lock().unwrap();
                        st.last_http_status = Some(done.status);
                        st.last_http_method = Some(done.method);
                        st.last_host = Some(done.host);
                        st.had_uncertain_write = false;
                        Ok(done.response)
                    }
                    Err(err) => {
                        if err.definitive_no_mutation {
                            self.clear_started_receipt();
                        } else if err.wrote_started {
                            self.state.lock().unwrap().had_uncertain_write = true;
                        }
                        if let Some(uncertain) = err.uncertain_post {
                            let mut st = self.state.lock().unwrap();
                            st.may_have_worked = Some(uncertain.clone());
                            st.had_uncertain_write = true;
                            let key = self.approval.action().idempotency_key.clone();
                            let by = Some(self.approval.by());
                            let _ = self.gateway.with(|core| {
                                core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                                    save_tool_receipt_may_have_worked(step, &key, &uncertain)
                                })
                            });
                        }
                        Err(err.message)
                    }
                }
            }
            _ => Err("this tool can't ask for that".to_owned()),
        }
    }
}

struct PreWriteReceipt<'a> {
    approval: &'a Approval<ExtensionToolAction>,
    idempotency_key: &'a str,
    permission_id: Option<PermissionId>,
    extension_id: &'a str,
    tool: &'a str,
    artifact_id: Option<ArtifactId>,
}

struct HttpDone {
    status: u16,
    method: Method,
    host: String,
    response: Value,
}

struct HttpErr {
    message: String,
    uncertain_post: Option<String>,
    definitive_no_mutation: bool,
    wrote_started: bool,
}

impl From<String> for HttpErr {
    fn from(message: String) -> Self {
        Self {
            message,
            uncertain_post: None,
            definitive_no_mutation: false,
            wrote_started: false,
        }
    }
}

pub fn host_is_idempotent(gateway: &Gateway, host: &str) -> bool {
    if host == OFFICIAL_PUBLIC_ARTIFACTS_HOST {
        return true;
    }
    let found = gateway.with(|core| core.view().read(|db| host_supports_idempotency(db, host)));
    found.unwrap_or(false)
}

async fn execute_http(
    gateway: &Gateway,
    allowed_hosts: &[String],
    ask: HttpAsk,
    bundles: &Mutex<BTreeMap<String, Vec<u8>>>,
    pre_write: Option<PreWriteReceipt<'_>>,
) -> std::result::Result<HttpDone, HttpErr> {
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
        other => return Err(format!("unsupported HTTP method: {other}").into()),
    };

    let at = address::read(&url)?;
    let host = at.host_str().unwrap_or_default().to_owned();
    if !is_usual(&at) || !allowed_hosts.iter().any(|allowed| allowed == &host) {
        return Err(format!("{host} isn't in this extension's declared hosts").into());
    }

    let mut req_headers = Vec::new();
    let mut has_content_type = false;
    let mut has_idempotency_key = false;
    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        let allowed = ALLOWED_HEADERS.contains(&lower.as_str()) || lower.starts_with("x-");
        if !allowed {
            return Err(format!("header {k:?} isn't allowed").into());
        }
        if lower == "content-type" {
            has_content_type = true;
        }
        if lower == "idempotency-key" && !v.trim().is_empty() {
            has_idempotency_key = true;
        }
        let name = HeaderName::from_bytes(lower.as_bytes())
            .map_err(|_| format!("invalid header name: {k}"))?;
        let val = HeaderValue::from_str(&v).map_err(|_| format!("invalid header value for {k}"))?;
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
            return Err(format!("unsupported compression: {mode}").into());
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
                )
                .into());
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
        )
        .into());
    }

    let http = gateway.with(|core| sign_ins::guarded(&core.view()));
    let http = http.map_err(str::to_owned)?;

    let is_write = req_method != Method::GET;
    let is_post = req_method == Method::POST;
    let known_idempotent = host_is_idempotent(gateway, &host);
    let mut wrote_started = false;

    if is_write && let Some(receipt) = pre_write {
        let by = Some(receipt.approval.by());
        let saved = gateway.with(|core| {
            core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                save_tool_receipt_started(
                    step,
                    receipt.idempotency_key,
                    receipt.permission_id,
                    receipt.extension_id,
                    receipt.tool,
                    receipt.artifact_id,
                    Some(&host),
                )
            })
        });
        saved.map_err(|err| err.to_string())?;
        wrote_started = true;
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

    let may_have_msg = |reason: &str| {
        if is_post && !known_idempotent {
            Some(format!(
                "It may have published to {host} ({reason}), and {host} hasn't confirmed idempotent retries. Check {host} before trying again."
            ))
        } else {
            None
        }
    };

    let sent = timeout(HTTP_TIMEOUT, builder.send()).await;
    let response = match sent {
        Ok(Ok(resp)) => resp,
        Ok(Err(error)) => {
            if error.is_connect() || !is_write {
                return Err(HttpErr {
                    message: format!("couldn't reach {host}"),
                    uncertain_post: None,
                    definitive_no_mutation: error.is_connect(),
                    wrote_started,
                });
            }
            let msg = format!("lost the connection to {host}");
            return Err(HttpErr {
                uncertain_post: may_have_msg("connection lost"),
                message: msg,
                definitive_no_mutation: false,
                wrote_started,
            });
        }
        Err(_) => {
            let msg = format!("{host} took too long");
            return Err(HttpErr {
                uncertain_post: may_have_msg("timed out"),
                message: msg,
                definitive_no_mutation: false,
                wrote_started,
            });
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
    let confirmed_idempotent = is_post
        && has_idempotency_key
        && status.is_success()
        && resp_headers
            .get("x-meh-idempotent")
            .is_some_and(|v| v.trim() == "1");
    if confirmed_idempotent {
        let _ = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                record_host_idempotent(step, &host)
            })
        });
    }

    if status.is_redirection() {
        return Err(HttpErr {
            message: format!("{host} tried to redirect ({})", status.as_u16()),
            uncertain_post: None,
            definitive_no_mutation: true,
            wrote_started,
        });
    }
    if status.is_server_error() {
        let msg = format!("{host} answered {}", status.as_u16());
        let uncertain = if is_post && !known_idempotent {
            Some(format!(
                "It may have published to {host} ({msg}), and {host} hasn't confirmed idempotent retries. Check {host} before trying again."
            ))
        } else {
            None
        };
        return Err(HttpErr {
            message: msg,
            uncertain_post: uncertain,
            definitive_no_mutation: false,
            wrote_started,
        });
    }

    let bytes = read_bounded(response, &host).await.map_err(|why| HttpErr {
        uncertain_post: if is_post && !known_idempotent && !confirmed_idempotent {
            Some(format!(
                "It may have published to {host} ({why}), and {host} hasn't confirmed idempotent retries. Check {host} before trying again."
            ))
        } else {
            None
        },
        message: why,
        definitive_no_mutation: status.is_client_error(),
        wrote_started,
    })?;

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

    Ok(HttpDone {
        status: status.as_u16(),
        method: req_method,
        host,
        response: json!({
            "status": status.as_u16(),
            "headers": resp_headers,
            "json": parsed_json,
            "text": text,
        }),
    })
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
        if out.len().saturating_add(chunk.len()) > LARGEST_ANSWER {
            return Err(format!("{host} answered more than meh takes"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
