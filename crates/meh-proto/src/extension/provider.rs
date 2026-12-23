use super::{
    SINCE_AGENTS, SINCE_PI_MESSAGES,
    account::{host_of, is_plain},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const KEY: &str = "${KEY}";
const MOST_HEADERS: usize = 8;
const LONGEST_HEADER: usize = 60;
const LONGEST_VALUE: usize = 200;
const MOST_WINDOWS: usize = 4;
const LONGEST_WINDOW: usize = 20;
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
    at: String,
    sends: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaidPlace {
    at: String,
    #[serde(default)]
    sends: Option<BTreeMap<String, String>>,
}

impl TryFrom<SaidPlace> for Place {
    type Error = String;

    fn try_from(SaidPlace { at, sends }: SaidPlace) -> Result<Self, String> {
        let refused = |why: &str| Err(format!("provider: {at} {why}"));
        if let Err(why) = host_of(&at) {
            return refused(&why);
        }
        if !path_of(&at).split('/').skip(1).all(is_a_step) {
            return refused("needs a plain path, without a / at its end");
        }
        let sends = sends.unwrap_or_else(as_a_bearer);
        if sends.len() > MOST_HEADERS || !sends.values().any(|value| value.contains(KEY)) {
            return refused("needs 1 to 8 headers, and one with ${KEY}");
        }
        if let Some(name) = sends.keys().find(|name| !is_a_header(name)) {
            return refused(&format!("can't be sent {name}"));
        }
        if let Some(value) = sends.values().find(|value| !is_a_value(value)) {
            return refused(&format!("can't be sent {value:?}"));
        }
        Ok(Self { at, sends })
    }
}

impl Place {
    pub fn at(&self) -> &str {
        &self.at
    }

    pub fn host(&self) -> &str {
        host_of(&self.at).unwrap_or_default()
    }

    pub fn path(&self) -> &str {
        path_of(&self.at)
    }

    pub fn over_https(&self) -> String {
        format!("https://{}{}", self.host(), self.path())
    }

    pub fn sends<'a>(&'a self, key: &'a str) -> impl Iterator<Item = (&'a str, String)> {
        let all = self.sends.iter();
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
    at: String,
    #[serde(default)]
    sends: Option<BTreeMap<String, String>>,
    left: String,
    #[serde(rename = "in")]
    currency: String,
}

impl TryFrom<SaidCredit> for Credit {
    type Error = String;

    fn try_from(said: SaidCredit) -> Result<Self, String> {
        let SaidCredit {
            at,
            sends,
            left,
            currency,
        } = said;
        if !is_a_pointer(&left) {
            return Err("provider: credit needs a place in the answer, such as /left".to_owned());
        }
        if currency != "usd" {
            return Err("provider: credit can only be in usd".to_owned());
        }
        let place = SaidPlace { at, sends }.try_into()?;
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
    at: String,
    #[serde(default)]
    sends: Option<BTreeMap<String, String>>,
    windows: BTreeMap<String, String>,
    used: String,
    resets: String,
}

impl TryFrom<SaidLimits> for Limits {
    type Error = String;

    fn try_from(said: SaidLimits) -> Result<Self, String> {
        let SaidLimits {
            at,
            sends,
            windows,
            used,
            resets,
        } = said;
        let is_named = |name: &String| (1..=LONGEST_WINDOW).contains(&name.len()) && is_plain(name);
        if !(1..=MOST_WINDOWS).contains(&windows.len()) || !windows.keys().all(is_named) {
            return Err("provider: limits needs 1 to 4 windows, such as week".to_owned());
        }
        if !windows
            .values()
            .chain([&used, &resets])
            .all(|its| is_a_pointer(its))
        {
            return Err("provider: limits needs places in the answer, such as /used".to_owned());
        }
        let place = SaidPlace { at, sends }.try_into()?;
        Ok(Self {
            place,
            windows,
            used,
            resets,
        })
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
    pub session: Option<String>,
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
    session: Option<String>,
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
            session,
        } = said;
        let is_blank = |its: &Option<String>| its.as_ref().is_some_and(|its| its.trim().is_empty());
        if is_blank(&name) || is_blank(&icon) {
            return Err("provider: its name and icon can be left out, but not empty".to_owned());
        }
        if apis.is_empty() {
            return Err("provider: apis says where its models are, at least one".to_owned());
        }
        if let Some(odd) = apis.values().find(|place| place.sends != as_a_bearer()) {
            let at = &odd.at;
            return Err(format!(
                "provider: {at} has to take its key as a bearer, which is all agents can send"
            ));
        }
        if let Some(Err(why)) = add_credit.as_deref().map(host_of) {
            return Err(format!("provider: add_credit {why}"));
        }
        if credit.is_some() && limits.is_some() {
            return Err("provider: it has either credit or limits".to_owned());
        }
        if let Some(name) = session.as_deref().filter(|name| !is_for_a_session(name)) {
            return Err(format!("provider: a session can't be sent as {name}"));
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
            session,
        })
    }
}

impl Provider {
    pub fn hosts(&self) -> BTreeSet<&str> {
        let credit = self.credit.as_ref().map(|credit| &credit.place);
        let limits = self.limits.as_ref().map(|limits| &limits.place);
        let others = [Some(&self.models), Some(&self.check), credit, limits];
        let all = self.apis.values().chain(others.into_iter().flatten());
        all.map(Place::host).collect()
    }

    pub fn is_called_its_own(&self) -> bool {
        self.name.is_some() || self.icon.is_some()
    }

    pub fn is_a_plan(&self) -> bool {
        self.limits.is_some() || self.session.is_some()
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
    use crate::extension::{Kept, Package, SINCE_PLANS_OF_PROVIDERS};
    use serde_json::{Value, json};

    fn said() -> Value {
        json!({
            "apis": {
                "messages": {"at": "https://models.acme.dev/api"},
                "responses": {"at": "https://acme.dev"},
            },
            "models": {
                "at": "https://models.acme.dev/api/v1/models",
                "sends": {"x-acme-key": "${KEY}", "x-acme-team": "a b"},
            },
            "check": {"at": "https://models.acme.dev/api/v1/key"},
            "credit": {"at": "https://pay.acme.dev/left", "left": "/data/left", "in": "usd"},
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
                .sends("k1")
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
            for place in ["/apis/messages/at", "/models/at", "/check/at", "/credit/at"] {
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
                json!({"at": "https://acme.dev"}),
                "unknown variant",
            ),
            ("/apis/messages/sends", json!({}), "one with ${KEY}"),
            (
                "/apis/messages/sends",
                json!({"x-api-key": "${KEY}"}),
                "as a bearer",
            ),
            (
                "/apis/messages/sends",
                json!({"x-key": "mine"}),
                "one with ${KEY}",
            ),
            (
                "/check/sends",
                json!({"host": "${KEY}"}),
                "can't be sent host",
            ),
            (
                "/check/sends",
                json!({"X-Key": "${KEY}"}),
                "can't be sent X-Key",
            ),
            (
                "/check/sends",
                json!({"x-key": "${KEY}\n"}),
                "can't be sent",
            ),
            (
                "/check/sends",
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
            "at": "https://plan.acme.dev/left",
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
            said["session"] = json!("x-acme-session");
            let (above, field) = field.rsplit_once('/').unwrap();
            said.pointer_mut(above).unwrap()[field] = value;
            serde_json::from_value::<Provider>(said).map_err(|why| why.to_string())
        };
        let fine = plan("/session", json!("x-acme-session")).unwrap();
        assert!(fine.is_a_plan() && fine.hosts().contains("plan.acme.dev"));
        for (at, value) in [
            ("/session", json!("authorization")),
            ("/session", json!("x-api-key")),
            ("/session", json!("meh-token")),
            ("/session", json!("X-Session")),
            ("/limits/windows", json!({})),
            ("/limits/windows", json!({"week": "usage"})),
            ("/limits/at", json!("http://plan.acme.dev/left")),
            ("/limits/used", json!("percent")),
        ] {
            assert!(plan(at, value.clone()).is_err(), "{at} as {value}");
        }
    }

    #[test]
    fn only_one_from_meh_brings_a_provider_and_it_runs_nothing() {
        let brings = |api: u32| {
            let place = json!({"at": "https://acme.dev/v1/models"});
            let provider = json!({"apis": {"messages": {"at": "https://acme.dev"}},
                "models": place, "check": place});
            let its = json!({"api": api, "name": "Acme", "provider": provider});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        let acme = brings(5);
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.brings().provider && !acme.brings().agent);
        let why = acme.can_be_yours().unwrap_err();
        assert!(
            why.contains("provider") && why.contains("come with meh"),
            "{why}"
        );
        let why = brings(4).is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 5"#), "{why}");
        let kept = Kept::without_files(&acme).with_files_of(&acme);
        assert!(kept.provider().is_some() && !kept.runs_on_devices());
        assert_eq!(kept.as_known_to(4), None);
        assert_eq!(kept.as_known_to(5).unwrap().provider(), kept.provider());
    }

    #[test]
    fn a_provider_with_a_plan_needs_the_api_that_knows_plans() {
        let said = |api: u32, also: Value| {
            let at = json!({"at": "https://acme.dev/v1"});
            let mut its = json!({"apis": {"responses": at}, "models": at, "check": at});
            let also = also.as_object().unwrap().clone();
            its.as_object_mut().unwrap().extend(also);
            let ours = json!({"api": api, "name": "Acme", "provider": its});
            let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
            Package::new(manifest.to_string(), "").is_all_known()
        };
        let limits = json!({"limits": {"at": "https://acme.dev/used",
            "windows": {"week": "/week"}, "used": "/used", "resets": "/resets"}});
        let older = SINCE_PLANS_OF_PROVIDERS - 1;
        for plan in [limits, json!({"session": "x-acme-session"})] {
            assert!(said(older, plan.clone()).is_err());
            assert_eq!(said(SINCE_PLANS_OF_PROVIDERS, plan), Ok(()));
        }
        assert_eq!(said(older, json!({})), Ok(()));
    }
}
