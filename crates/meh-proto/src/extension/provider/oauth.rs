use super::{
    super::account::{host_of, is_plain},
    LONGEST_HEADER, LONGEST_VALUE, is_a_pointer, is_a_step, is_a_value, path_of,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MOST_SCOPES: usize = 100;
const MOST_EXTRA_PARAMS: usize = 8;
const LONGEST_CLIENT: usize = 128;
const REDIRECT_PARAM: &str = "redirect_uri";
const RESERVED_OAUTH_PARAMS: [&str; 16] = [
    "client_id",
    "client_secret",
    "grant_type",
    "device_code",
    "refresh_token",
    "scope",
    "code",
    REDIRECT_PARAM,
    "response_type",
    "response_mode",
    "state",
    "code_challenge",
    "code_challenge_method",
    "code_verifier",
    "request",
    "request_uri",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenBody {
    #[default]
    Form,
    Json,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExtraParam {
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SaidIdentity")]
pub struct ProviderIdentity {
    pub url: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidIdentity {
    url: String,
    subject: String,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    workspace: Option<String>,
}

impl TryFrom<SaidIdentity> for ProviderIdentity {
    type Error = String;

    fn try_from(said: SaidIdentity) -> Result<Self, String> {
        let SaidIdentity {
            url,
            subject,
            account,
            label,
            workspace,
        } = said;
        if let Err(why) = host_of(&url) {
            return Err(format!("provider: oauth.identity.url {why}"));
        }
        if !is_a_pointer(&subject) {
            return Err(
                "provider: oauth.identity.subject needs a JSON pointer, such as /id".into(),
            );
        }
        for (name, pointer) in [
            ("account", account.as_deref()),
            ("label", label.as_deref()),
            ("workspace", workspace.as_deref()),
        ] {
            if let Some(pointer) = pointer
                && !is_a_pointer(pointer)
            {
                return Err(format!(
                    "provider: oauth.identity.{name} needs a JSON pointer, such as /name"
                ));
            }
        }
        Ok(Self {
            url,
            subject,
            account,
            label,
            workspace,
        })
    }
}

impl ProviderIdentity {
    pub fn host(&self) -> &str {
        host_of(&self.url).unwrap_or_default()
    }
}

fn default_allow_key() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthStart {
    DeviceCode { url: String },
    Browser { url: String, redirect_param: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthClient {
    Known(String),
    Registered { url: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthGrant {
    Session {
        client: OAuthClient,
        identity: ProviderIdentity,
        revocation: Option<String>,
    },
    ApiKey {
        pointer: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SaidOAuth")]
pub struct ProviderOAuth {
    pub start: OAuthStart,
    pub token: String,
    pub grant: OAuthGrant,
    pub scopes: BTreeSet<String>,
    pub body: TokenBody,
    pub extra_params: BTreeMap<String, ExtraParam>,
    pub allow_key: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidOAuth {
    #[serde(default)]
    device_authorization: Option<String>,
    #[serde(default)]
    authorization: Option<String>,
    #[serde(default)]
    redirect_param: Option<String>,
    token: String,
    #[serde(default)]
    revocation: Option<String>,
    #[serde(default)]
    registration: Option<String>,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    scopes: BTreeSet<String>,
    #[serde(default)]
    body: TokenBody,
    #[serde(default)]
    extra_params: BTreeMap<String, ExtraParam>,
    #[serde(default)]
    identity: Option<ProviderIdentity>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default = "default_allow_key")]
    allow_key: bool,
}

fn endpoint_host<'a>(name: &str, url: &'a str) -> Result<&'a str, String> {
    let host = host_of(url).map_err(|why| format!("provider: oauth.{name} {why}"))?;
    match path_of(url).split('/').skip(1).all(is_a_step) {
        true => Ok(host),
        false => Err(format!("provider: oauth.{name} needs a plain path")),
    }
}

fn is_param_name(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    (1..=LONGEST_HEADER).contains(&name.len()) && name.bytes().all(is_fine)
}

impl TryFrom<SaidOAuth> for ProviderOAuth {
    type Error = String;

    fn try_from(said: SaidOAuth) -> Result<Self, String> {
        let SaidOAuth {
            device_authorization,
            authorization,
            redirect_param,
            token,
            revocation,
            registration,
            client,
            scopes,
            body,
            extra_params,
            identity,
            key,
            allow_key,
        } = said;
        let token_host = endpoint_host("token", &token)?;
        let beside_token = [
            ("device_authorization", &device_authorization),
            ("revocation", &revocation),
            ("registration", &registration),
        ];
        for (name, url) in beside_token {
            if let Some(url) = url
                && endpoint_host(name, url)? != token_host
            {
                return Err(format!(
                    "provider: oauth.{name} and oauth.token need the same host"
                ));
            }
        }
        if let Some(redirect_param) = &redirect_param {
            let is_taken = redirect_param != REDIRECT_PARAM
                && RESERVED_OAUTH_PARAMS.contains(&redirect_param.as_str());
            if authorization.is_none() || !is_param_name(redirect_param) || is_taken {
                return Err(
                    "provider: oauth.redirect_param names how oauth.authorization is told where \
                     to come back to"
                        .into(),
                );
            }
        }
        let start = match (device_authorization, authorization) {
            (Some(url), None) => OAuthStart::DeviceCode { url },
            (None, Some(url)) => {
                endpoint_host("authorization", &url)?;
                let redirect_param = redirect_param.unwrap_or_else(|| REDIRECT_PARAM.to_owned());
                OAuthStart::Browser {
                    url,
                    redirect_param,
                }
            }
            _ => {
                return Err(
                    "provider: oauth needs either device_authorization or authorization".into(),
                );
            }
        };
        if let Some(client) = &client
            && (client.is_empty() || client.len() > LONGEST_CLIENT || !is_plain(client))
        {
            return Err("provider: oauth.client must be a non-empty plain identifier".into());
        }
        if scopes.len() > MOST_SCOPES || !scopes.iter().all(|s| !s.is_empty() && is_plain(s)) {
            return Err("provider: oauth.scopes can have at most 100 plain entries".into());
        }
        if extra_params.len() > MOST_EXTRA_PARAMS {
            return Err("provider: oauth.extra_params can have at most 8 entries".into());
        }
        for (name, value) in &extra_params {
            let is_the_redirect = matches!(
                &start,
                OAuthStart::Browser { redirect_param, .. } if redirect_param == name
            );
            let is_reserved = RESERVED_OAUTH_PARAMS.contains(&name.as_str()) || is_the_redirect;
            if !is_param_name(name) || is_reserved {
                return Err(format!("provider: oauth.extra_params cannot set {name:?}"));
            }
            if let ExtraParam::Text(text) = value
                && (text.len() > LONGEST_VALUE || !is_a_value(text))
            {
                return Err(format!(
                    "provider: oauth.extra_params.{name} has an invalid value"
                ));
            }
        }
        let is_in_the_browser = matches!(start, OAuthStart::Browser { .. });
        let grant = match key {
            Some(pointer) => {
                if !is_a_pointer(&pointer) {
                    return Err("provider: oauth.key needs a JSON pointer, such as /key".into());
                }
                let has_a_session = client.is_some()
                    || registration.is_some()
                    || identity.is_some()
                    || revocation.is_some()
                    || !scopes.is_empty();
                if !is_in_the_browser || has_a_session || !allow_key {
                    return Err(
                        "provider: oauth.key is for a browser sign-in that answers with an API \
                         key, without client, registration, scopes, identity or revocation"
                            .into(),
                    );
                }
                OAuthGrant::ApiKey { pointer }
            }
            None => {
                let client = match (client, registration) {
                    (Some(id), None) => OAuthClient::Known(id),
                    (None, Some(url)) if is_in_the_browser => OAuthClient::Registered { url },
                    _ => {
                        return Err(
                            "provider: oauth needs a client, or a registration for a browser \
                             sign-in"
                                .into(),
                        );
                    }
                };
                let identity = identity.ok_or("provider: oauth needs an identity")?;
                OAuthGrant::Session {
                    client,
                    identity,
                    revocation,
                }
            }
        };
        Ok(Self {
            start,
            token,
            grant,
            scopes,
            body,
            extra_params,
            allow_key,
        })
    }
}

impl ProviderOAuth {
    pub fn token_host(&self) -> &str {
        host_of(&self.token).unwrap_or_default()
    }

    pub fn identity(&self) -> Option<&ProviderIdentity> {
        match &self.grant {
            OAuthGrant::Session { identity, .. } => Some(identity),
            OAuthGrant::ApiKey { .. } => None,
        }
    }

    pub fn uses_browser(&self) -> bool {
        matches!(self.start, OAuthStart::Browser { .. })
    }

    pub fn scope(&self) -> Option<String> {
        let all: Vec<_> = self.scopes.iter().map(String::as_str).collect();
        (!all.is_empty()).then(|| all.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Provider,
            tests::{said, with},
        },
        *,
    };
    use crate::extension::{API, InstalledExtension, Package};
    use serde_json::{Value, json};

    #[test]
    fn provider_oauth_validates_hosts_params_and_projects_cleanly_for_older_workers() {
        let oauth = || {
            json!({
                "device_authorization": "https://auth.acme.dev/device/code",
                "token": "https://auth.acme.dev/device/token",
                "revocation": "https://auth.acme.dev/oauth/revoke",
                "client": "meh",
                "body": "json",
                "extra_params": {"supports_org_scope": true},
                "identity": {
                    "url": "https://auth.acme.dev/api/v2/me",
                    "subject": "/credential/user/id",
                    "account": "/workspace/id",
                    "label": "/credential/user/email",
                    "workspace": "/workspace/name",
                },
            })
        };
        let mut full = said();
        full["oauth"] = oauth();
        let parsed: Provider = serde_json::from_value(full.clone()).unwrap();
        assert!(parsed.has_oauth() && parsed.allows_key());
        assert!(parsed.hosts().contains("auth.acme.dev"));

        let pkg = Package::new(
            json!({"extensions": {"tools.meh": {"api": API, "name": "Acme", "provider": full}}})
                .to_string(),
            "",
        );
        assert_eq!(pkg.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&pkg).with_files_of(&pkg);
        let stripped = kept.without_provider_oauth().unwrap();
        assert!(!stripped.provider().unwrap().has_oauth());
        let older = kept.as_known_to(17).unwrap();
        assert!(!older.provider().unwrap().has_oauth());

        for (field, value, why) in [
            ("token", json!("https://other.acme.dev/token"), "same host"),
            (
                "revocation",
                json!("https://other.acme.dev/revoke"),
                "same host",
            ),
            ("client", json!(""), "non-empty"),
            ("extra_params", json!({"client_id": "bad"}), "cannot set"),
            ("extra_params", json!({"grant_type": "bad"}), "cannot set"),
            ("client", Value::Null, "needs a client"),
            ("identity", Value::Null, "needs an identity"),
            (
                "authorization",
                json!("https://auth.acme.dev/authorize"),
                "either device_authorization or authorization",
            ),
            ("redirect_param", json!("callback_url"), "redirect_param"),
            ("key", json!("/key"), "oauth.key is for a browser sign-in"),
            (
                "identity",
                json!({"url": "https://evil.dev/me", "subject": "/id"}),
                "oauth host or a provider host",
            ),
            (
                "identity",
                json!({"url": "https://auth.acme.dev/me", "subject": "id"}),
                "JSON pointer",
            ),
        ] {
            let mut bad = said();
            let mut bad_oauth = oauth();
            bad_oauth[field] = value;
            bad["oauth"] = bad_oauth;
            let err = serde_json::from_value::<Provider>(bad)
                .unwrap_err()
                .to_string();
            assert!(err.contains(why), "{field}: {err}");
        }
    }

    fn with_oauth(oauth: &Value) -> Result<Provider, String> {
        with("/oauth", oauth.clone())
    }

    #[test]
    fn a_browser_sign_in_keeps_a_session_or_gets_a_key() {
        let session = json!({
            "authorization": "https://login.other.dev/oauth/authorize",
            "token": "https://auth.acme.dev/oauth/token",
            "revocation": "https://auth.acme.dev/oauth/revoke",
            "registration": "https://auth.acme.dev/register",
            "scopes": ["gateway", "offline_access"],
            "identity": {"url": "https://auth.acme.dev/me", "subject": "/id"},
        });
        let provider = with_oauth(&session).unwrap();
        assert!(provider.has_oauth() && provider.has_browser_sign_in() && provider.allows_key());
        let hosts = provider.hosts();
        assert!(hosts.contains("auth.acme.dev"));
        assert!(
            !hosts.contains("login.other.dev"),
            "only the person's browser goes there"
        );
        let oauth = provider.oauth.unwrap();
        assert_eq!(oauth.scope().unwrap(), "gateway offline_access");
        let start = OAuthStart::Browser {
            url: "https://login.other.dev/oauth/authorize".into(),
            redirect_param: "redirect_uri".into(),
        };
        assert_eq!(oauth.start, start);

        let key = json!({
            "authorization": "https://acme.dev/auth",
            "redirect_param": "callback_url",
            "token": "https://acme.dev/api/keys",
            "body": "json",
            "extra_params": {"key_label": "meh"},
            "key": "/key",
        });
        let oauth = with_oauth(&key).unwrap().oauth.unwrap();
        assert_eq!(oauth.identity(), None);
        let grant = OAuthGrant::ApiKey {
            pointer: "/key".into(),
        };
        assert_eq!(oauth.grant, grant);

        let same_host = "need the same host";
        let evil = "https://evil.dev/x";
        for (its, field, value, why) in [
            (&session, "token", json!(evil), same_host),
            (&session, "revocation", json!(evil), same_host),
            (&session, "registration", json!(evil), same_host),
            (
                &session,
                "authorization",
                json!("http://login.other.dev/a"),
                "https://",
            ),
            (
                &session,
                "authorization",
                json!("https://10.0.0.1/a"),
                "authorization",
            ),
            (
                &session,
                "authorization",
                json!("https://login.other.dev/a?state=mine"),
                "without a ?",
            ),
            (
                &session,
                "authorization",
                json!("https://login.other.dev/a/../b"),
                "plain path",
            ),
            (&session, "client", json!("meh"), "needs a client"),
            (&session, "registration", Value::Null, "needs a client"),
            (&session, "identity", Value::Null, "needs an identity"),
            (
                &session,
                "extra_params",
                json!({"state": "x"}),
                "cannot set",
            ),
            (
                &session,
                "extra_params",
                json!({"code_challenge": "x"}),
                "cannot set",
            ),
            (
                &key,
                "extra_params",
                json!({"callback_url": "x"}),
                "cannot set",
            ),
            (&key, "redirect_param", json!("state"), "redirect_param"),
            (&key, "redirect_param", json!("a b"), "redirect_param"),
            (&key, "key", json!("key"), "JSON pointer"),
            (&key, "allow_key", json!(false), "oauth.key"),
            (&key, "client", json!("meh"), "oauth.key"),
            (&key, "scopes", json!(["all"]), "oauth.key"),
        ] {
            let mut bad = its.clone();
            bad[field] = value;
            let said = with_oauth(&bad).unwrap_err();
            assert!(said.contains(why), "{field}: {said}");
        }
    }
}
