//! Using your ChatGPT plan through OpenAI's "Sign in with ChatGPT" for open-source apps.
//! You sign in once. The gateway keeps the sign-in and renews it, and workers are only
//! ever lent the access token, which lasts an hour.
//! <https://developers.openai.com/siwc/token-sharing-open-source>

use crate::now_ms;
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};

const OPENAI: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
/// Stands for "no registration yet". OpenAI answers with one of our own.
const NEW: &str = "dynamic_agent_client";
/// Without this one, signing in says who you are and nothing more.
const USE_PLAN: &str = "chatgpt.tokens.use.direct";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// Renewed this long before it ends, so a worker that's briefly away still has a good one.
const MARGIN_MS: u64 = 20 * 60 * 1000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't reach OpenAI. Try again")]
    Unreachable,
    /// The sign-in is over, and only you can start another.
    #[error("ChatGPT wants you to sign in again")]
    Over,
    #[error("{0}")]
    Refused(String),
}

type Result<T> = std::result::Result<T, Error>;

fn refused(why: &str) -> Error {
    Error::Refused(why.to_owned())
}

/// One account's registration, and its tokens while you're signed in.
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    /// Issued by OpenAI for this account and workspace. Also what the account is known by.
    pub id: String,
    pub subject: String,
    pub email: Option<String>,
    /// Says who's coming back, the next time you sign in.
    id_token: String,
    tokens: Option<Tokens>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: String,
    ends_ms: u64,
}

impl Session {
    pub fn read(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }

    pub fn kept(&self) -> String {
        serde_json::to_string(self).expect("a session is always valid JSON")
    }

    /// What workers are lent.
    pub fn access(&self) -> Option<&str> {
        let tokens = self.tokens.as_ref().filter(|t| t.ends_ms > now_ms())?;
        Some(&tokens.access)
    }

    pub fn needs_renewing(&self) -> bool {
        let tokens = self.tokens.as_ref();
        tokens.is_some_and(|t| t.ends_ms < now_ms() + MARGIN_MS)
    }

    pub fn end_soon(&mut self) {
        if let Some(tokens) = &mut self.tokens {
            tokens.ends_ms = now_ms() + 60_000;
        }
    }

    pub fn end(&mut self) {
        self.tokens = None;
    }
}

/// A sign-in that's open in a browser now.
pub struct Attempt {
    state: String,
    nonce: String,
    verifier: String,
    redirect: String,
    again: Option<Session>,
}

#[derive(Clone, Deserialize)]
struct Endpoints {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    revocation_endpoint: Option<String>,
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    expires_in: u64,
    scope: Option<String>,
}

pub struct OpenAi {
    http: reqwest::Client,
    at: String,
    endpoints: tokio::sync::OnceCell<Endpoints>,
}

fn random() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// As HTML forms and query strings write it.
fn form(fields: &[(&str, &str)]) -> String {
    let mut all = url::form_urlencoded::Serializer::new(String::new());
    all.extend_pairs(fields).finish()
}

impl OpenAi {
    /// Another address only in tests.
    pub fn address() -> String {
        std::env::var("MEH_OPENAI_AUTH").unwrap_or_else(|_| OPENAI.to_owned())
    }

    pub fn new(at: String) -> Self {
        let http = meh_link::tls::internet().timeout(Duration::from_secs(30));
        Self {
            http: http.build().expect("the client's settings are fixed"),
            at,
            endpoints: Default::default(),
        }
    }

    async fn endpoints(&self) -> Result<&Endpoints> {
        let find = async {
            let url = format!("{}/.well-known/openid-configuration", self.at);
            let found: Endpoints = self.get(&url).await?;
            let its = |url: &str| url.starts_with(&format!("{}/", self.at));
            let all = [
                Some(&found.authorization_endpoint),
                Some(&found.token_endpoint),
                Some(&found.jwks_uri),
                found.revocation_endpoint.as_ref(),
            ];
            if found.issuer.trim_end_matches('/') != self.at
                || !all.into_iter().flatten().all(|url| its(url))
            {
                return Err(refused("OpenAI's sign-in isn't where it should be"));
            }
            Ok(found)
        };
        self.endpoints.get_or_try_init(|| find).await
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let reply = self.http.get(url).send().await;
        let reply = reply.map_err(|_| Error::Unreachable)?;
        if !reply.status().is_success() {
            return Err(Error::Unreachable);
        }
        let bytes = reply.bytes().await.map_err(|_| Error::Unreachable)?;
        serde_json::from_slice(&bytes).map_err(|_| Error::Unreachable)
    }

    /// The page to open. `host` is this gateway's own ID for OpenAI, and says nothing else.
    pub async fn begin(
        &self,
        redirect: String,
        host: &str,
        again: Option<Session>,
    ) -> Result<(String, Attempt)> {
        // Anywhere else, the answer would go to somebody else.
        let port = redirect.strip_prefix("http://127.0.0.1:");
        let port = port.and_then(|rest| rest.strip_suffix("/auth/callback"));
        if !port.is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port > 0)) {
            return Err(refused("that isn't an address sign-in can come back to"));
        }
        let endpoints = self.endpoints().await?;
        let attempt = Attempt {
            state: random(),
            nonce: random(),
            verifier: random(),
            redirect,
            again,
        };
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&attempt.verifier));
        let mut fields = vec![
            ("ext_agent_host_id", host),
            ("response_type", "code"),
            ("redirect_uri", &attempt.redirect),
            ("scope", SCOPE),
            ("resource", RESOURCE),
            ("state", &attempt.state),
            ("nonce", &attempt.nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ];
        match &attempt.again {
            None => fields.extend([("client_id", NEW), ("agent_name_hint", "meh")]),
            Some(session) => {
                fields.extend([
                    ("client_id", &*session.id),
                    ("id_token_hint", &session.id_token),
                ]);
                fields.extend(session.email.as_deref().map(|email| ("login_hint", email)));
            }
        }
        let url = format!("{}?{}", endpoints.authorization_endpoint, form(&fields));
        Ok((url, attempt))
    }

    /// `back` is the address the browser was sent back to.
    pub async fn finish(&self, attempt: Attempt, back: &str) -> Result<Session> {
        let (_, query) = back.split_once('?').ok_or_else(|| {
            refused("that isn't the address ChatGPT sent you back to. Copy all of it")
        })?;
        let query = query.split('#').next().unwrap_or_default();
        let said: BTreeMap<_, _> = url::form_urlencoded::parse(query.as_bytes()).collect();
        let get = |name: &str| said.get(name).map(AsRef::as_ref);
        if get("state") != Some(&attempt.state) {
            return Err(refused(
                "that answer belongs to another sign-in. Start again",
            ));
        }
        match get("error") {
            Some("access_denied") => return Err(refused("you said no to ChatGPT's question")),
            Some(_) => return Err(refused("ChatGPT couldn't sign you in. Start again")),
            None => {}
        }
        let known = attempt.again.as_ref().map(|session| &*session.id);
        let id = match (known, get("client_id")) {
            (Some(known), None) => known,
            (Some(known), Some(id)) if id == known => known,
            (None, Some(id)) if id.starts_with("oaiapp_") => id,
            _ => return Err(refused("ChatGPT didn't finish connecting meh. Start again")),
        };
        let code = get("code").ok_or_else(|| refused("ChatGPT's answer had no code in it"))?;
        let granted = self
            .exchange(&[
                ("grant_type", "authorization_code"),
                ("client_id", id),
                ("code", code),
                ("code_verifier", &attempt.verifier),
                ("redirect_uri", &attempt.redirect),
                ("resource", RESOURCE),
            ])
            .await
            .map_err(|error| match error {
                Error::Over => refused("that sign-in took too long. Start again"),
                error => error,
            })?;
        let unsure = || refused("couldn't make sure that answer came from ChatGPT. Start again");
        let id_token = granted.id_token.clone().ok_or_else(unsure)?;
        let claims = self.verify(&id_token, id).await?.ok_or_else(unsure)?;
        if claims["nonce"] != attempt.nonce.as_str() {
            return Err(unsure());
        }
        let subject = claims["sub"].as_str().ok_or_else(unsure)?.to_owned();
        let expected = attempt.again.as_ref().map(|session| &session.subject);
        if expected.is_some_and(|expected| *expected != subject) {
            return Err(refused("that's a different ChatGPT account"));
        }
        let scope = granted.scope.as_deref().unwrap_or_default();
        if !scope.split(' ').any(|scope| scope == USE_PLAN) {
            return Err(refused(
                "meh isn't allowed to use your ChatGPT plan. Sign in again, and leave \
                 \"Use your ChatGPT plan\" on",
            ));
        }
        Ok(Session {
            id: id.to_owned(),
            subject,
            email: claims["email"].as_str().map(str::to_owned),
            id_token,
            tokens: Some(tokens(granted, None)?),
        })
    }

    /// Each renewal replaces the refresh token too, so there must only be one at a time.
    pub async fn renew(&self, session: &mut Session) -> Result<()> {
        let old = session.tokens.clone().ok_or(Error::Over)?;
        let granted = self
            .exchange(&[
                ("grant_type", "refresh_token"),
                ("client_id", &session.id),
                ("refresh_token", &old.refresh),
                ("resource", RESOURCE),
            ])
            .await?;
        if let Some(id_token) = &granted.id_token {
            session.id_token.clone_from(id_token);
        }
        session.tokens = Some(tokens(granted, Some(old.refresh))?);
        Ok(())
    }

    /// Tell OpenAI it's over. If that fails, you can still disconnect meh in ChatGPT.
    pub async fn revoke(&self, session: &Session) -> Result<()> {
        let Some(tokens) = &session.tokens else {
            return Ok(());
        };
        let endpoints = self.endpoints().await?;
        let Some(url) = &endpoints.revocation_endpoint else {
            return Ok(());
        };
        let body = form(&[
            ("token", &tokens.refresh),
            ("token_type_hint", "refresh_token"),
            ("client_id", &session.id),
        ]);
        let reply = self.post(url, body).await?;
        reply
            .status()
            .is_success()
            .then_some(())
            .ok_or(Error::Unreachable)
    }

    async fn post(&self, url: &str, body: String) -> Result<reqwest::Response> {
        let post = self.http.post(url).body(body);
        let post = post.header("content-type", "application/x-www-form-urlencoded");
        post.send().await.map_err(|_| Error::Unreachable)
    }

    async fn exchange(&self, fields: &[(&str, &str)]) -> Result<Granted> {
        let endpoints = self.endpoints().await?;
        let reply = self.post(&endpoints.token_endpoint, form(fields)).await?;
        let status = reply.status();
        let bytes = reply.bytes().await.map_err(|_| Error::Unreachable)?;
        if status.is_success() {
            return serde_json::from_slice(&bytes).map_err(|_| Error::Unreachable);
        }
        // Said in a few shapes. Only the code matters, and the rest stays out of logs.
        let said: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let code = [&said["error"], &said["error"]["code"], &said["code"]];
        let code = code.into_iter().find_map(Value::as_str).unwrap_or_default();
        Err(match code {
            "invalid_grant"
            | "invalid_refresh_token"
            | "token_expired"
            | "refresh_token_expired"
            | "refresh_token_invalidated"
            | "refresh_token_reused" => Error::Over,
            _ if status.is_server_error() || matches!(status.as_u16(), 408 | 429) => {
                Error::Unreachable
            }
            code => {
                tracing::error!(
                    "error.type" = code,
                    "http.response.status_code" = status.as_u16(),
                    "OpenAI refused a sign-in"
                );
                refused("OpenAI refused that sign-in. Start again")
            }
        })
    }

    /// The claims, if OpenAI signed them for this client and they haven't ended.
    async fn verify(&self, token: &str, client: &str) -> Result<Option<Value>> {
        let endpoints = self.endpoints().await?;
        let keys: Value = self.get(&endpoints.jwks_uri).await?;
        let claims = signed(token, &keys);
        Ok(claims.filter(|claims| {
            let audience = &claims["aud"];
            let ours = audience == client
                || audience
                    .as_array()
                    .is_some_and(|all| all.iter().any(|one| one == client));
            // Clocks differ a little.
            let ends = claims["exp"].as_u64().unwrap_or_default() + 60;
            ours && claims["iss"] == endpoints.issuer.as_str() && ends > now_ms() / 1000
        }))
    }
}

fn tokens(granted: Granted, before: Option<String>) -> Result<Tokens> {
    let refresh = granted.refresh_token.or(before);
    Ok(Tokens {
        access: granted.access_token,
        refresh: refresh.ok_or_else(|| refused("ChatGPT didn't let meh stay signed in"))?,
        ends_ms: now_ms() + granted.expires_in * 1000,
    })
}

/// A JWT's claims, if one of these keys signed it.
fn signed(token: &str, keys: &Value) -> Option<Value> {
    let (message, signature) = token.rsplit_once('.')?;
    let (header, claims) = message.split_once('.')?;
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text).ok();
    let header: Value = serde_json::from_slice(&decode(header)?).ok()?;
    // Never let the token choose how it's checked.
    if header["alg"] != "RS256" {
        return None;
    }
    let mut keys = keys["keys"].as_array()?.iter();
    let key = keys.find(|key| key["kty"] == "RSA" && key["kid"] == header["kid"])?;
    let part = |name: &str| decode(key[name].as_str()?);
    let key = RsaPublicKeyComponents {
        n: part("n")?,
        e: part("e")?,
    };
    let signature = decode(signature)?;
    key.verify(&RSA_PKCS1_2048_8192_SHA256, message.as_bytes(), &signature)
        .ok()?;
    serde_json::from_slice(&decode(claims)?).ok()
}
