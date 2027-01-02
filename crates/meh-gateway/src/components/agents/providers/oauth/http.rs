use super::super::LONGEST;
use crate::{
    Result,
    shared::{
        account::{refused, whole},
        signing_in::form,
    },
};
use meh_link::scoped_http::ScopedHttpClient;
use meh_proto::{
    extension::{ProviderIdentity, TokenBody},
    profile::ProviderAccount,
};
use reqwest::{
    StatusCode,
    header::{ACCEPT, CONTENT_TYPE},
};
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::time::timeout;
use url::Url;

const MAX_RESPONSE: usize = 256 * 1024;
const MAX_LABEL: usize = 128;
pub(super) const MAX_ID: usize = 512;
const MAX_EXPIRES_S: u64 = 30 * 24 * 60 * 60;
const DEFAULT_EXPIRES_S: u64 = 60 * 60;

#[derive(Deserialize)]
pub(super) struct TokenReply {
    pub(super) access_token: String,
    #[serde(default)]
    pub(super) refresh_token: Option<String>,
    #[serde(default)]
    pub(super) expires_in: Option<u64>,
}

pub(super) fn clamp_expires_ms(expires_in: Option<u64>) -> u64 {
    let seconds = expires_in.unwrap_or(DEFAULT_EXPIRES_S).min(MAX_EXPIRES_S);
    seconds.saturating_mul(1000)
}

pub(super) async fn post_oauth(
    http: &ScopedHttpClient,
    url_str: &str,
    body_kind: TokenBody,
    fields: &Map<String, Value>,
) -> std::result::Result<(StatusCode, Value), String> {
    let url = Url::parse(url_str).map_err(|_| "invalid OAuth endpoint".to_owned())?;
    let host = url.host_str().unwrap_or("provider").to_owned();
    let req = http
        .client()
        .post(url.clone())
        .header(ACCEPT, "application/json");
    let req = match body_kind {
        TokenBody::Json => req
            .header(CONTENT_TYPE, "application/json")
            .body(Value::Object(fields.clone()).to_string()),
        TokenBody::Form => {
            let pairs: Vec<(String, String)> = fields
                .iter()
                .map(|(k, v)| {
                    let s = match v {
                        Value::String(s) => s.clone(),
                        Value::Bool(b) => b.to_string(),
                        other => other.to_string(),
                    };
                    (k.clone(), s)
                })
                .collect();
            let refs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            req.header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(form(&refs))
        }
    };
    let sent = timeout(LONGEST, req.send())
        .await
        .map_err(|_| format!("{host} took too long"))?
        .map_err(|err| {
            tracing::warn!("exception.message" = %err.without_url(), "provider OAuth request failed");
            format!("couldn't reach {host}")
        })?;
    let status = sent.status();
    if status.is_redirection() {
        return Err(format!("{host} tried to redirect an OAuth request"));
    }
    let mut room = MAX_RESPONSE;
    let bytes = whole(sent, &host, &mut room, MAX_RESPONSE)
        .await
        .map_err(|e| e.to_string())?;
    let json = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    Ok((status, json))
}

pub(super) async fn fetch_identity(
    http: &ScopedHttpClient,
    identity: &ProviderIdentity,
    access_token: &str,
    provider_name: &str,
) -> Result<ProviderAccount> {
    let url = Url::parse(&identity.url).map_err(|_| refused("invalid identity endpoint"))?;
    let host = url.host_str().unwrap_or("provider");
    let keyed = http
        .with(
            &url,
            [(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {access_token}"),
            )],
        )
        .map_err(|_| refused("couldn't sign identity request"))?;
    let req = http
        .client()
        .get(url.clone())
        .header(ACCEPT, "application/json");
    let resp = timeout(LONGEST, keyed.sends(req))
        .await
        .map_err(|_| refused(format!("{host} took too long")))?
        .map_err(|err| {
            tracing::warn!("exception.message" = %err.without_url(), "provider identity fetch failed");
            refused(format!("couldn't reach {host}"))
        })?;
    if !resp.status().is_success() {
        return Err(refused(format!(
            "{provider_name} couldn't identify this account (HTTP {})",
            resp.status().as_u16()
        )));
    }
    let mut room = MAX_RESPONSE;
    let bytes = whole(resp, host, &mut room, MAX_RESPONSE).await?;
    let json: Value = serde_json::from_slice(&bytes)
        .map_err(|_| refused(format!("{host} returned invalid identity JSON")))?;
    let pick_id = |pointer: &str| -> Result<Option<String>> {
        let Some(raw) = json.pointer(pointer).and_then(Value::as_str).map(str::trim) else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }
        if raw.len() > MAX_ID {
            return Err(refused(format!(
                "{provider_name} returned an account identifier that is too long"
            )));
        }
        Ok(Some(raw.to_owned()))
    };
    let pick_label = |pointer: &str| -> Option<String> {
        let raw = json.pointer(pointer)?.as_str()?.trim();
        (!raw.is_empty()).then(|| raw.chars().take(MAX_LABEL).collect())
    };
    let subject = pick_id(&identity.subject)?.ok_or_else(|| {
        refused(format!(
            "{provider_name} didn't return an account identifier"
        ))
    })?;
    let account_id = match identity.account.as_deref() {
        Some(pointer) => pick_id(pointer)?,
        None => None,
    };
    Ok(ProviderAccount {
        subject,
        account_id,
        label: identity.label.as_deref().and_then(pick_label),
        workspace: identity.workspace.as_deref().and_then(pick_label),
    })
}
