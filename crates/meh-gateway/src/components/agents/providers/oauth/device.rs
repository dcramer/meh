use super::http::{TokenReply, post_oauth};
use crate::{Result, shared::account::refused};
use meh_link::scoped_http::ScopedHttpClient;
use meh_proto::extension::{ExtraParam, ProviderOAuth};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Map, Value};
use url::Url;

pub(super) const MIN_DEVICE_EXPIRES_S: u64 = 60;
pub(super) const DEFAULT_DEVICE_EXPIRES_S: u64 = 10 * 60;
pub(super) const MAX_DEVICE_EXPIRES_S: u64 = 60 * 60;
pub(super) const DEFAULT_POLL_INTERVAL_S: u64 = 5;
pub(super) const MAX_POLL_INTERVAL_S: u64 = 60;
pub(super) const MAX_SLOW_DOWN_INTERVAL_S: u64 = 300;
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

#[derive(Clone, Debug)]
pub(super) struct DevicePoll {
    pub(super) client_id: String,
    pub(super) device_code: String,
    pub(super) interval_s: u64,
    pub(super) failures: u32,
}

#[derive(Deserialize)]
pub(super) struct DeviceReply {
    pub(super) device_code: String,
    pub(super) user_code: String,
    #[serde(default)]
    pub(super) verification_uri: Option<String>,
    #[serde(default)]
    pub(super) verification_uri_complete: Option<String>,
    #[serde(default)]
    pub(super) expires_in: Option<u64>,
    #[serde(default)]
    pub(super) interval: Option<u64>,
}

pub(super) enum PollOutcome {
    Granted(TokenReply),
    Pending,
    SlowDown,
    Denied,
    Expired,
    Transient,
    Failed(String),
}

pub(super) fn resolve_verification_url(
    device_authorization: &str,
    device: &DeviceReply,
) -> Result<String> {
    let base = Url::parse(device_authorization)
        .map_err(|_| refused("provider sign-in endpoint is invalid"))?;
    let raw = device
        .verification_uri_complete
        .as_deref()
        .or(device.verification_uri.as_deref())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| refused("provider didn't return a sign-in link"))?;
    let resolved = base
        .join(raw)
        .map_err(|_| refused("provider returned an invalid sign-in link"))?;
    if resolved.scheme() != "https"
        || resolved.origin() != base.origin()
        || !resolved.username().is_empty()
        || resolved.password().is_some()
    {
        return Err(refused("provider returned a sign-in link to another site"));
    }
    if let Some(plain) = device.verification_uri.as_deref() {
        let plain_resolved = base
            .join(plain)
            .map_err(|_| refused("provider returned an invalid sign-in link"))?;
        if plain_resolved.origin() != base.origin()
            || !plain_resolved.username().is_empty()
            || plain_resolved.password().is_some()
        {
            return Err(refused("provider returned a sign-in link to another site"));
        }
    }
    Ok(resolved.into())
}

pub(super) async fn request_device_code(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    at: &str,
    client_id: &str,
) -> Result<DeviceReply> {
    let mut fields = Map::new();
    fields.insert("client_id".into(), client_id.into());
    if let Some(scope) = oauth.scope() {
        fields.insert("scope".into(), Value::String(scope));
    }
    for (name, param) in &oauth.extra_params {
        let val = match param {
            ExtraParam::Bool(b) => Value::Bool(*b),
            ExtraParam::Text(s) => Value::String(s.clone()),
        };
        fields.insert(name.clone(), val);
    }
    let (status, json) = post_oauth(http, at, oauth.body, &fields)
        .await
        .map_err(refused)?;
    if !status.is_success() {
        return Err(refused(format!(
            "couldn't start sign-in (HTTP {})",
            status.as_u16()
        )));
    }
    let reply: DeviceReply = serde_json::from_value(json)
        .map_err(|_| refused("provider returned an invalid device sign-in response"))?;
    if reply.device_code.trim().is_empty() || reply.user_code.trim().is_empty() {
        return Err(refused("provider returned an empty device sign-in code"));
    }
    Ok(reply)
}

pub(super) async fn poll_device_token(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    poll: &DevicePoll,
) -> PollOutcome {
    let mut fields = Map::new();
    fields.insert("client_id".into(), Value::String(poll.client_id.clone()));
    fields.insert("grant_type".into(), Value::String(DEVICE_GRANT.into()));
    fields.insert(
        "device_code".into(),
        Value::String(poll.device_code.clone()),
    );
    let (status, json) = match post_oauth(http, &oauth.token, oauth.body, &fields).await {
        Ok(res) => res,
        Err(_) => return PollOutcome::Transient,
    };
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return PollOutcome::Transient;
    }
    if let Some(error) = json.get("error").and_then(Value::as_str) {
        return match error {
            "authorization_pending" => PollOutcome::Pending,
            "slow_down" => PollOutcome::SlowDown,
            "access_denied" => PollOutcome::Denied,
            "expired_token" => PollOutcome::Expired,
            other => PollOutcome::Failed(format!("sign-in failed ({other})")),
        };
    }
    if !status.is_success() {
        return PollOutcome::Failed(format!("sign-in failed (HTTP {})", status.as_u16()));
    }
    match serde_json::from_value::<TokenReply>(json) {
        Ok(token) if !token.access_token.trim().is_empty() => PollOutcome::Granted(token),
        _ => PollOutcome::Failed("provider returned invalid sign-in credentials".into()),
    }
}
