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
const RESERVED_OAUTH_PARAMS: [&str; 8] = [
    "client_id",
    "client_secret",
    "grant_type",
    "device_code",
    "refresh_token",
    "scope",
    "code",
    "redirect_uri",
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SaidOAuth")]
pub struct ProviderOAuth {
    pub device_authorization: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation: Option<String>,
    pub client: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub scopes: BTreeSet<String>,
    #[serde(default)]
    pub body: TokenBody,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_params: BTreeMap<String, ExtraParam>,
    pub identity: ProviderIdentity,
    #[serde(default = "default_allow_key")]
    pub allow_key: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidOAuth {
    device_authorization: String,
    token: String,
    #[serde(default)]
    revocation: Option<String>,
    client: String,
    #[serde(default)]
    scopes: BTreeSet<String>,
    #[serde(default)]
    body: TokenBody,
    #[serde(default)]
    extra_params: BTreeMap<String, ExtraParam>,
    identity: ProviderIdentity,
    #[serde(default = "default_allow_key")]
    allow_key: bool,
}

impl TryFrom<SaidOAuth> for ProviderOAuth {
    type Error = String;

    fn try_from(said: SaidOAuth) -> Result<Self, String> {
        let SaidOAuth {
            device_authorization,
            token,
            revocation,
            client,
            scopes,
            body,
            extra_params,
            identity,
            allow_key,
        } = said;
        let auth_host = host_of(&device_authorization)
            .map_err(|why| format!("provider: oauth.device_authorization {why}"))?;
        let token_host = host_of(&token).map_err(|why| format!("provider: oauth.token {why}"))?;
        if token_host != auth_host {
            return Err(
                "provider: oauth.device_authorization and oauth.token need the same host".into(),
            );
        }
        if let Some(revocation) = &revocation {
            let rev_host =
                host_of(revocation).map_err(|why| format!("provider: oauth.revocation {why}"))?;
            if rev_host != auth_host {
                return Err(
                    "provider: oauth.revocation needs the same host as oauth.device_authorization"
                        .into(),
                );
            }
        }
        if client.is_empty() || client.len() > LONGEST_CLIENT || !is_plain(&client) {
            return Err("provider: oauth.client must be a non-empty plain identifier".into());
        }
        if scopes.len() > MOST_SCOPES || !scopes.iter().all(|s| !s.is_empty() && is_plain(s)) {
            return Err("provider: oauth.scopes can have at most 100 plain entries".into());
        }
        if extra_params.len() > MOST_EXTRA_PARAMS {
            return Err("provider: oauth.extra_params can have at most 8 entries".into());
        }
        for (name, value) in &extra_params {
            let valid_name = !name.is_empty()
                && name.len() <= LONGEST_HEADER
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            if !valid_name || RESERVED_OAUTH_PARAMS.contains(&name.as_str()) {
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
        Ok(Self {
            device_authorization,
            token,
            revocation,
            client,
            scopes,
            body,
            extra_params,
            identity,
            allow_key,
        })
    }
}

impl ProviderOAuth {
    pub fn host(&self) -> &str {
        host_of(&self.device_authorization).unwrap_or_default()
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
            allowed_hosts.insert(oauth.host());
            if !allowed_hosts.contains(oauth.identity.host()) {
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
            hosts.insert(oauth.host());
            hosts.insert(oauth.identity.host());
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
}
