use super::{
    SINCE_AGENTS, SINCE_PI_MESSAGES,
    account::{host_of, is_plain},
};
use crate::quota::window_minutes;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const KEY: &str = "${KEY}";
const MOST_HEADERS: usize = 8;
const LONGEST_HEADER: usize = 60;
const LONGEST_VALUE: usize = 200;
const MOST_WINDOWS: usize = 4;
const LONGEST_WINDOW: usize = 20;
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
const MEHS_OWN: &str = "meh-";
const CARRIES_A_KEY: [&str; 3] = ["authorization", "x-api-key", "x-goog-api-key"];
const NOT_FOR_A_KEY: [&str; 16] = [
    "accept",
    "accept-encoding",
    "connection",
    "content-encoding",
    "content-length",
    "content-type",
    "cookie",
    "expect",
    "host",
    "keep-alive",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "user-agent",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Api {
    Messages,
    Responses,
    ChatCompletions,
    Gemini,
    PiMessages,
}

impl Api {
    pub fn path(self) -> &'static str {
        match self {
            Self::Messages => "/v1/messages",
            Self::Responses => "/responses",
            Self::ChatCompletions => "/chat/completions",
            Self::Gemini => "/v1beta/models",
            Self::PiMessages => "/messages",
        }
    }

    pub fn is_known_to(self, api: u32) -> bool {
        self.since() <= api
    }

    pub(super) fn since(self) -> u32 {
        match self {
            Self::Messages | Self::Responses | Self::ChatCompletions | Self::Gemini => SINCE_AGENTS,
            Self::PiMessages => SINCE_PI_MESSAGES,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SaidPlace")]
pub struct Place {
    url: String,
    headers: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidPlace {
    url: String,
    #[serde(default)]
    headers: Option<BTreeMap<String, String>>,
}

impl TryFrom<SaidPlace> for Place {
    type Error = String;

    fn try_from(SaidPlace { url, headers }: SaidPlace) -> Result<Self, String> {
        let refused = |why: &str| Err(format!("provider: {url} {why}"));
        if let Err(why) = host_of(&url) {
            return refused(&why);
        }
        if !path_of(&url).split('/').skip(1).all(is_a_step) {
            return refused("needs a plain path, without a / at its end");
        }
        let headers = headers.unwrap_or_else(as_a_bearer);
        if headers.len() > MOST_HEADERS || !headers.values().any(|value| value.contains(KEY)) {
            return refused("needs 1 to 8 headers, and one with ${KEY}");
        }
        if let Some(name) = headers.keys().find(|name| !is_a_header(name)) {
            return refused(&format!("can't be sent {name}"));
        }
        if let Some(value) = headers.values().find(|value| !is_a_value(value)) {
            return refused(&format!("can't be sent {value:?}"));
        }
        Ok(Self { url, headers })
    }
}

impl Place {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn host(&self) -> &str {
        host_of(&self.url).unwrap_or_default()
    }

    pub fn path(&self) -> &str {
        path_of(&self.url)
    }

    pub fn headers_with<'a>(&'a self, key: &'a str) -> impl Iterator<Item = (&'a str, String)> {
        let all = self.headers.iter();
        all.map(move |(name, value)| (name.as_str(), value.replace(KEY, key)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SaidCredit")]
pub struct Credit {
    pub place: Place,
    pub left: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidCredit {
    url: String,
    #[serde(default)]
    headers: Option<BTreeMap<String, String>>,
    left: String,
    #[serde(rename = "in")]
    currency: String,
}

impl TryFrom<SaidCredit> for Credit {
    type Error = String;

    fn try_from(said: SaidCredit) -> Result<Self, String> {
        let SaidCredit {
            url,
            headers,
            left,
            currency,
        } = said;
        if !is_a_pointer(&left) {
            return Err("provider: credit needs a place in the answer, such as /left".to_owned());
        }
        if currency != "usd" {
            return Err("provider: credit can only be in usd".to_owned());
        }
        let place = SaidPlace { url, headers }.try_into()?;
        Ok(Self { place, left })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SaidLimits")]
pub struct Limits {
    pub place: Place,
    pub windows: BTreeMap<String, String>,
    pub used: String,
    pub resets: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidLimits {
    url: String,
    #[serde(default)]
    headers: Option<BTreeMap<String, String>>,
    windows: BTreeMap<String, String>,
    used: String,
    resets: String,
}

impl TryFrom<SaidLimits> for Limits {
    type Error = String;

    fn try_from(said: SaidLimits) -> Result<Self, String> {
        let SaidLimits {
            url,
            headers,
            windows,
            used,
            resets,
        } = said;
        let is_named = |name: &String| {
            let is_a_time = window_minutes(name).is_some_and(|minutes| minutes > 0);
            is_a_time && name.len() <= LONGEST_WINDOW && is_plain(name)
        };
        if !(1..=MOST_WINDOWS).contains(&windows.len()) || !windows.keys().all(is_named) {
            return Err("provider: limits needs 1 to 4 windows, such as 5-hour or week".to_owned());
        }
        if !windows
            .values()
            .chain([&used, &resets])
            .all(|its| is_a_pointer(its))
        {
            return Err("provider: limits needs places in the answer, such as /used".to_owned());
        }
        let place = SaidPlace { url, headers }.try_into()?;
        Ok(Self {
            place,
            windows,
            used,
            resets,
        })
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Said")]
pub struct Provider {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub apis: BTreeMap<Api, Place>,
    pub models: Place,
    pub check: Place,
    pub credit: Option<Credit>,
    pub add_credit: Option<String>,
    pub limits: Option<Limits>,
    pub session_header: Option<String>,
    pub oauth: Option<ProviderOAuth>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    apis: BTreeMap<Api, Place>,
    models: Place,
    check: Place,
    #[serde(default)]
    credit: Option<Credit>,
    #[serde(default)]
    add_credit: Option<String>,
    #[serde(default)]
    limits: Option<Limits>,
    #[serde(default)]
    session_header: Option<String>,
    #[serde(default)]
    oauth: Option<ProviderOAuth>,
}

impl TryFrom<Said> for Provider {
    type Error = String;

    fn try_from(said: Said) -> Result<Self, String> {
        let Said {
            name,
            icon,
            apis,
            models,
            check,
            credit,
            add_credit,
            limits,
            session_header,
            oauth,
        } = said;
        let is_blank = |its: &Option<String>| its.as_ref().is_some_and(|its| its.trim().is_empty());
        if is_blank(&name) || is_blank(&icon) {
            return Err("provider: its name and icon can be left out, but not empty".to_owned());
        }
        if apis.is_empty() {
            return Err("provider: apis says where its models are, at least one".to_owned());
        }
        if let Some(odd) = apis.values().find(|place| place.headers != as_a_bearer()) {
            let url = &odd.url;
            return Err(format!(
                "provider: {url} has to take its key as a bearer, which is all agents can send"
            ));
        }
        if let Some(Err(why)) = add_credit.as_deref().map(host_of) {
            return Err(format!("provider: add_credit {why}"));
        }
        if credit.is_some() && limits.is_some() {
            return Err("provider: it has either credit or limits".to_owned());
        }
        if let Some(name) = session_header
            .as_deref()
            .filter(|name| !is_for_a_session(name))
        {
            return Err(format!("provider: a session can't be sent as {name}"));
        }
        if let Some(oauth) = &oauth {
            let mut allowed_hosts: BTreeSet<&str> = apis
                .values()
                .chain([&models, &check])
                .chain(credit.as_ref().map(|c| &c.place))
                .chain(limits.as_ref().map(|l| &l.place))
                .map(Place::host)
                .collect();
            allowed_hosts.insert(oauth.token_host());
            let identity = oauth.identity();
            if identity.is_some_and(|its| !allowed_hosts.contains(its.host())) {
                return Err(
                    "provider: oauth.identity.url must be on the oauth host or a provider host"
                        .into(),
                );
            }
        }
        Ok(Self {
            name,
            icon,
            apis,
            models,
            check,
            credit,
            add_credit,
            limits,
            session_header,
            oauth,
        })
    }
}

impl Provider {
    pub fn hosts(&self) -> BTreeSet<&str> {
        let credit = self.credit.as_ref().map(|credit| &credit.place);
        let limits = self.limits.as_ref().map(|limits| &limits.place);
        let others = [Some(&self.models), Some(&self.check), credit, limits];
        let all = self.apis.values().chain(others.into_iter().flatten());
        let mut hosts: BTreeSet<&str> = all.map(Place::host).collect();
        if let Some(oauth) = &self.oauth {
            hosts.insert(oauth.token_host());
            hosts.extend(oauth.identity().map(ProviderIdentity::host));
        }
        hosts
    }

    pub fn is_called_its_own(&self) -> bool {
        self.name.is_some() || self.icon.is_some()
    }

    pub fn is_a_plan(&self) -> bool {
        self.limits.is_some() || self.session_header.is_some()
    }

    pub fn has_oauth(&self) -> bool {
        self.oauth.is_some()
    }

    pub fn has_browser_sign_in(&self) -> bool {
        self.oauth.as_ref().is_some_and(ProviderOAuth::uses_browser)
    }

    pub fn allows_key(&self) -> bool {
        self.oauth.as_ref().is_none_or(|oauth| oauth.allow_key)
    }
}

fn is_a_pointer(place: &str) -> bool {
    place.starts_with('/') && is_plain(place)
}

fn is_for_a_session(name: &str) -> bool {
    is_a_header(name) && !name.starts_with(MEHS_OWN) && !CARRIES_A_KEY.contains(&name)
}

fn as_a_bearer() -> BTreeMap<String, String> {
    BTreeMap::from([("authorization".into(), format!("Bearer {KEY}"))])
}

fn path_of(url: &str) -> &str {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    rest.find('/').map_or("", |at| &rest[at..])
}

fn is_a_step(step: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    !step.is_empty() && step.bytes().all(is_fine) && !step.bytes().all(|byte| byte == b'.')
}

fn is_a_header(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    let is_short = (1..=LONGEST_HEADER).contains(&name.len());
    is_short && name.bytes().all(is_fine) && !NOT_FOR_A_KEY.contains(&name)
}

fn is_a_value(value: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_graphic() || c == ' ';
    let is_all_filled_in = !value.replace(KEY, "").contains("${");
    value.len() <= LONGEST_VALUE && value.chars().all(is_fine) && is_all_filled_in
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, InstalledExtension, Package};
    use serde_json::{Value, json};

    fn said() -> Value {
        json!({
            "apis": {
                "messages": {"url": "https://models.acme.dev/api"},
                "responses": {"url": "https://acme.dev"},
            },
            "models": {
                "url": "https://models.acme.dev/api/v1/models",
                "headers": {"x-acme-key": "${KEY}", "x-acme-team": "a b"},
            },
            "check": {"url": "https://models.acme.dev/api/v1/key"},
            "credit": {"url": "https://pay.acme.dev/left", "left": "/data/left", "in": "usd"},
            "add_credit": "https://acme.dev/credits",
        })
    }

    fn with(pointer: &str, value: Value) -> Result<Provider, String> {
        let mut said = said();
        let (above, field) = pointer.rsplit_once('/').unwrap();
        said.pointer_mut(above).unwrap()[field] = value;
        serde_json::from_value(said).map_err(|why| why.to_string())
    }

    #[test]
    fn it_says_where_each_api_is_and_how_the_key_is_sent_there() {
        let its: Provider = serde_json::from_value(said()).unwrap();
        let sent = |place: &Place| {
            let all = place
                .headers_with("k1")
                .map(|(name, value)| (name.to_owned(), value));
            all.collect::<Vec<_>>()
        };
        let bearer = [("authorization".to_owned(), "Bearer k1".to_owned())];
        assert_eq!(sent(&its.apis[&Api::Messages]), bearer);
        let named = [("x-acme-key", "k1"), ("x-acme-team", "a b")];
        let named = named.map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(sent(&its.models), named);
        let place = &its.apis[&Api::Messages];
        assert_eq!((place.host(), place.path()), ("models.acme.dev", "/api"));
        assert_eq!(its.apis[&Api::Responses].path(), "");
        let hosts: Vec<_> = its.hosts().into_iter().collect();
        assert_eq!(hosts, ["acme.dev", "models.acme.dev", "pay.acme.dev"]);
    }

    #[test]
    fn a_key_never_goes_where_nobody_can_see_that_it_would() {
        for odd in [
            "http://acme.dev/api",
            "https://acme.dev:8443/api",
            "https://key@acme.dev/api",
            "https://localhost/api",
            "https://10.0.0.1/api",
            "https://acme.dev/api/",
            "https://acme.dev//api",
            "https://acme.dev/a/../b",
            "https://acme.dev/a%2fb",
            "https://acme.dev/api?key=1",
        ] {
            for place in [
                "/apis/messages/url",
                "/models/url",
                "/check/url",
                "/credit/url",
            ] {
                assert!(with(place, json!(odd)).is_err(), "{place} at {odd}");
            }
        }
        assert!(with("/add_credit", json!("http://acme.dev")).is_err());
    }

    #[test]
    fn what_this_meh_cant_send_or_read_is_refused() {
        for (at, value, why) in [
            ("/apis", json!({}), "at least one"),
            (
                "/apis/telepathy",
                json!({"url": "https://acme.dev"}),
                "unknown variant",
            ),
            ("/apis/messages/headers", json!({}), "one with ${KEY}"),
            (
                "/apis/messages/headers",
                json!({"x-api-key": "${KEY}"}),
                "as a bearer",
            ),
            (
                "/apis/messages/headers",
                json!({"x-key": "mine"}),
                "one with ${KEY}",
            ),
            (
                "/check/headers",
                json!({"host": "${KEY}"}),
                "can't be sent host",
            ),
            (
                "/check/headers",
                json!({"X-Key": "${KEY}"}),
                "can't be sent X-Key",
            ),
            (
                "/check/headers",
                json!({"x-key": "${KEY}\n"}),
                "can't be sent",
            ),
            (
                "/check/headers",
                json!({"x-key": "${KEY} ${HOME}"}),
                "can't be sent",
            ),
            ("/models/body", json!("{}"), "unknown field"),
            ("/credit/left", json!("left"), "a place in the answer"),
            ("/credit/in", json!("eur"), "only be in usd"),
        ] {
            let said = with(at, value).unwrap_err();
            assert!(said.contains(why), "{at}: {said}");
        }
    }

    #[test]
    fn a_plan_says_its_limits_or_credit_and_a_session_never_replaces_a_key() {
        let limits = json!({
            "url": "https://plan.acme.dev/left",
            "windows": {"5-hour": "/usage/rolling", "week": "/usage/weekly"},
            "used": "/percent",
            "resets": "/resetsAt",
        });
        let both = with("/limits", limits.clone()).unwrap_err();
        assert!(both.contains("credit"), "{both}");

        let plan = |field: &str, value: Value| {
            let mut said = said();
            said.as_object_mut().unwrap().remove("credit");
            said["limits"] = limits.clone();
            said["session_header"] = json!("x-acme-session");
            let (above, field) = field.rsplit_once('/').unwrap();
            said.pointer_mut(above).unwrap()[field] = value;
            serde_json::from_value::<Provider>(said).map_err(|why| why.to_string())
        };
        let fine = plan("/session_header", json!("x-acme-session")).unwrap();
        assert!(fine.is_a_plan() && fine.hosts().contains("plan.acme.dev"));
        for (at, value) in [
            ("/session_header", json!("authorization")),
            ("/session_header", json!("x-api-key")),
            ("/session_header", json!("meh-token")),
            ("/session_header", json!("X-Session")),
            ("/limits/windows", json!({})),
            ("/limits/windows", json!({"week": "usage"})),
            ("/limits/windows", json!({"5h": "/usage"})),
            ("/limits/windows", json!({"0-day": "/usage"})),
            ("/limits/url", json!("http://plan.acme.dev/left")),
            ("/limits/used", json!("percent")),
        ] {
            assert!(plan(at, value.clone()).is_err(), "{at} as {value}");
        }
    }

    #[test]
    fn only_one_from_meh_brings_a_provider_and_it_runs_nothing() {
        let its = json!({"api": API, "name": "Acme", "provider": said()});
        let acme = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.brings().provider && !acme.brings().agent);
        let why = acme.can_be_yours().unwrap_err();
        assert!(
            why.contains("provider") && why.contains("come with meh"),
            "{why}"
        );
        let kept = InstalledExtension::without_files(&acme);
        assert!(kept.provider().is_some() && !kept.runs_a_program() && !kept.is_an_agent());
    }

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
