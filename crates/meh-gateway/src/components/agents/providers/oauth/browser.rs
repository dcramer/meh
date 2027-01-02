use super::http::{MAX_ID, TokenReply, post_oauth};
use crate::{
    Result,
    shared::{
        account::refused,
        signing_in::{client_metadata, comes_back_to_this_device},
    },
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_daemon_common::random_token::random_token;
use meh_link::{api::Hidden, scoped_http::ScopedHttpClient};
use meh_proto::extension::{ExtraParam, OAuthClient, OAuthGrant, ProviderOAuth, TokenBody};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt};
use url::Url;

const MAX_KEY: usize = 4096;

#[derive(Clone, PartialEq)]
pub(super) struct Attempt {
    client_id: Option<String>,
    redirect: String,
    state: String,
    verifier: String,
    answer: Option<Answer>,
}

#[derive(Clone, PartialEq)]
struct Answer {
    back: String,
    code: Option<String>,
}

impl fmt::Debug for Attempt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a browser sign-in")
    }
}

pub(super) enum Answered {
    Code,
    Again,
    Denied,
    Failed,
}

impl Attempt {
    pub(super) fn client_id(&self) -> &str {
        self.client_id.as_deref().unwrap_or_default()
    }

    pub(super) fn is_answered(&self) -> bool {
        self.answer.is_some()
    }

    pub(super) fn take_code(&mut self) -> Option<String> {
        self.answer.as_mut()?.code.take()
    }

    pub(super) fn is_answered_by(&mut self, Hidden(back): &Hidden) -> Result<Answered> {
        let back = back.trim();
        if let Some(answer) = &self.answer {
            return match answer.back == back {
                true => Ok(Answered::Again),
                false => Err(refused("that sign-in is already complete")),
            };
        }
        let url = Url::parse(back).map_err(|_| {
            refused("that isn't the address you were redirected to. Copy the full address")
        })?;
        let said: BTreeMap<_, _> = url.query_pairs().collect();
        let get = |name: &str| said.get(name).map(AsRef::<str>::as_ref);
        let error = get("error");
        let is_its_answer = match get("state") {
            Some(state) => state == self.state,
            None => error.is_some(),
        };
        if !is_its_answer {
            return Err(refused(
                "that response belongs to another sign-in. Start again",
            ));
        }
        match error {
            Some("access_denied") => return Ok(Answered::Denied),
            Some(_) => return Ok(Answered::Failed),
            None => {}
        }
        let code = get("code").filter(|code| !code.trim().is_empty());
        let code = code
            .ok_or_else(|| refused("that address doesn't contain a code. Copy the full address"))?;
        self.answer = Some(Answer {
            back: back.to_owned(),
            code: Some(code.to_owned()),
        });
        Ok(Answered::Code)
    }
}

pub(super) async fn begin(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    (authorization, redirect_param): (&str, &str),
    redirect: Option<String>,
    provider_name: &str,
) -> Result<(String, Attempt)> {
    let redirect = redirect.ok_or_else(|| {
        refused(format!(
            "this version of the app can't sign in to {provider_name}. Update it"
        ))
    })?;
    if !comes_back_to_this_device(&redirect) {
        return Err(refused("that redirect address isn't supported"));
    }
    let client_id = match &oauth.grant {
        OAuthGrant::ApiKey { .. } => None,
        OAuthGrant::Session { client, .. } => Some(match client {
            OAuthClient::Known(id) => id.clone(),
            OAuthClient::Registered { url } => {
                register(http, url, oauth, &redirect, provider_name).await?
            }
        }),
    };
    let attempt = Attempt {
        client_id,
        redirect,
        state: random_token(),
        verifier: random_token(),
        answer: None,
    };
    let mut url =
        Url::parse(authorization).map_err(|_| refused("provider sign-in endpoint is invalid"))?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&attempt.verifier));
    let extra = oauth.extra_params.iter().map(|(name, value)| {
        let value = match value {
            ExtraParam::Bool(is) => is.to_string(),
            ExtraParam::Text(text) => text.clone(),
        };
        (name, value)
    });
    let client = attempt.client_id.as_deref();
    let client = client.map(|id| [("response_type", "code"), ("client_id", id)]);
    url.query_pairs_mut()
        .extend_pairs(client.into_iter().flatten())
        .append_pair(redirect_param, &attempt.redirect)
        .append_pair("state", &attempt.state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .extend_pairs(oauth.scope().map(|scope| ("scope", scope)))
        .extend_pairs(extra);
    Ok((url.into(), attempt))
}

async fn register(
    http: &ScopedHttpClient,
    at: &str,
    oauth: &ProviderOAuth,
    redirect: &str,
    provider_name: &str,
) -> Result<String> {
    let mut fields = Map::new();
    if let Value::Object(about) = client_metadata(&[redirect]) {
        fields.extend(about);
    }
    fields.extend(
        oauth
            .scope()
            .map(|scope| ("scope".to_owned(), scope.into())),
    );
    let (status, json) = post_oauth(http, at, TokenBody::Json, &fields)
        .await
        .map_err(refused)?;
    if !status.is_success() {
        return Err(refused(format!(
            "{provider_name} rejected sign-in (HTTP {})",
            status.as_u16()
        )));
    }
    let method = json.get("token_endpoint_auth_method");
    let needs_a_secret = method.is_some_and(|its| its != "none");
    let id = json.get("client_id").and_then(Value::as_str);
    let id = id.filter(|id| is_sendable(id, MAX_ID) && !needs_a_secret);
    id.map(str::to_owned).ok_or_else(|| {
        refused(format!(
            "{provider_name} returned an unsupported app registration"
        ))
    })
}

fn is_sendable(text: &str, most: usize) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_graphic())
}

pub(super) enum Exchanged {
    Session(TokenReply),
    ApiKey(Hidden),
}

pub(super) async fn exchange(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    attempt: &Attempt,
    code: String,
    provider_name: &str,
) -> std::result::Result<Exchanged, String> {
    let mut fields = vec![("code", code), ("code_verifier", attempt.verifier.clone())];
    match &oauth.grant {
        OAuthGrant::Session { .. } => fields.extend([
            ("grant_type", "authorization_code".to_owned()),
            ("client_id", attempt.client_id().to_owned()),
            ("redirect_uri", attempt.redirect.clone()),
        ]),
        OAuthGrant::ApiKey { .. } => fields.push(("code_challenge_method", "S256".to_owned())),
    }
    let fields = fields.into_iter();
    let fields = fields.map(|(name, value)| (name.to_owned(), value.into()));
    let (status, json) = post_oauth(http, &oauth.token, oauth.body, &fields.collect()).await?;
    if json.get("error").and_then(Value::as_str) == Some("invalid_grant") {
        return Err("This sign-in expired or was already used. Start again.".to_owned());
    }
    if !status.is_success() || json.get("error").is_some_and(|its| !its.is_null()) {
        return Err(format!(
            "{provider_name} couldn't finish the sign-in (HTTP {}). Start again.",
            status.as_u16()
        ));
    }
    let odd = || format!("{provider_name} returned an unexpected response. Start again.");
    match &oauth.grant {
        OAuthGrant::Session { .. } => serde_json::from_value::<TokenReply>(json)
            .ok()
            .filter(|reply| !reply.access_token.trim().is_empty())
            .map(Exchanged::Session)
            .ok_or_else(odd),
        OAuthGrant::ApiKey { pointer } => json
            .pointer(pointer)
            .and_then(Value::as_str)
            .filter(|key| is_sendable(key, MAX_KEY))
            .map(|key| Exchanged::ApiKey(Hidden(key.to_owned())))
            .ok_or_else(odd),
    }
}
