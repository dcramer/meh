use super::{Hidden, endpoint::endpoint};
use crate::{
    seen,
    shared::{
        self, Export, ExportTo, State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{
    extension::{Account, ExtensionId, Kept},
    id::ClickId,
};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HOST, HeaderName};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const TRACES: &str = "/v1/traces";
const SENTRY_AUTH: &str = "x-sentry-auth";
const LONGEST_LABEL: usize = 200;
const LARGEST_VALUE: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetExport {
    pub to: ExportTo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Hidden>,
}

endpoint!(SetExport: PUT "/v2/export" (), Admin => ());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveExport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click: Option<ClickId>,
}

endpoint!(RemoveExport: DELETE "/v2/export" (), Admin => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TryExport {}

endpoint!(TryExport: POST "/v2/export/try" (), Admin => ());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendThreadsTo {
    pub extension: ExtensionId,
    pub drawn_for: String,
    pub url: String,
    pub pointer: String,
    pub label: String,
    #[serde(default)]
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click: Option<ClickId>,
}

endpoint!(
    SendThreadsTo: PUT "/v2/extensions/{extension}/destination" (extension), Admin => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndDestination {
    pub extension: ExtensionId,
    pub drawn_for: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click: Option<ClickId>,
}

endpoint!(
    EndDestination: DELETE "/v2/extensions/{extension}/destination" (extension), Admin => ()
);

#[derive(Clone, Debug, PartialEq)]
pub enum GoesTo {
    Yours(Export),
    Extension {
        id: ExtensionId,
        its: shared::Destination,
        on_since_ms: u64,
    },
}

impl GoesTo {
    pub fn to(&self) -> ExportTo {
        match self {
            Self::Yours(its) => its.to.clone(),
            Self::Extension { its, .. } => ExportTo::Sentry {
                dsn: its.dsn.clone(),
            },
        }
    }

    pub fn takes(&self, began_ms: u64, ended_ms: u64) -> bool {
        match self {
            Self::Yours(its) => ended_ms >= its.since_ms,
            Self::Extension {
                its, on_since_ms, ..
            } => ended_ms >= its.since_ms && began_ms >= *on_since_ms,
        }
    }

    pub fn mark(&self) -> String {
        match self {
            Self::Yours(its) => format!("yours/{}", its.since_ms),
            Self::Extension {
                id,
                its,
                on_since_ms,
            } => format!("{id}/{}/{on_since_ms}", its.since_ms),
        }
    }
}

impl State {
    pub fn picked_last(&self) -> Option<GoesTo> {
        let picked = self.destinations.iter();
        let picked = picked.max_by_key(|(_, its)| its.since_ms);
        let is_older = |since_ms| picked.is_some_and(|(_, its)| its.since_ms >= since_ms);
        let export = self.export.as_ref();
        match export.filter(|export| !is_older(export.since_ms)) {
            Some(export) => Some(GoesTo::Yours(export.clone())),
            None => picked.map(|(id, its)| GoesTo::Extension {
                id: *id,
                its: its.clone(),
                on_since_ms: self
                    .installed_since(id.as_str())
                    .map_or(0, |(_, on_since_ms)| on_since_ms),
            }),
        }
    }

    pub fn threads_go_to(&self) -> Option<GoesTo> {
        self.picked_last().filter(|picked| match picked {
            GoesTo::Yours(_) => true,
            GoesTo::Extension { id, its, .. } => {
                self.has_on(id.as_str()) && self.may_send(*id, its)
            }
        })
    }

    pub fn may_send(&self, id: ExtensionId, its: &shared::Destination) -> bool {
        let sends = self.about(id.as_str()).is_some_and(|its| its.may_export);
        let signed_in = self.accounts.get(&id).filter(|_| self.is_signed_in(id));
        let is_theirs = signed_in.is_some_and(|now| now.since_ms == its.signed_in_ms);
        sends && is_theirs && its.installation == self.installation(id.as_str())
    }
}

fn goes_there(one: &ExportTo, other: &ExportTo) -> bool {
    match (one.destination(), other.destination()) {
        (Ok(one), Ok(other)) => one.address == other.address,
        _ => one == other,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub extension: ExtensionId,
    pub label: String,
    pub value: Value,
    pub dsn: String,
}

impl Picked {
    pub fn check(label: &str, value: &Value) -> Result<(), CantSet> {
        if label.trim().is_empty() || label.chars().count() > LONGEST_LABEL {
            let why = format!("What it's called has 1 to {LONGEST_LABEL} letters.");
            return Err(CantSet::Refused(why));
        }
        if value.to_string().len() > LARGEST_VALUE {
            let why = format!("Its value can have {LARGEST_VALUE} bytes at most.");
            return Err(CantSet::Refused(why));
        }
        Ok(())
    }

    pub fn found_at(pointer: &str, answer: &Value) -> String {
        let dsn = answer.pointer(pointer).and_then(Value::as_str);
        dsn.unwrap_or_default().to_owned()
    }

    fn host(&self) -> String {
        let to = ExportTo::Sentry {
            dsn: self.dsn.clone(),
        };
        to.host().unwrap_or_default()
    }

    pub fn is_at(dsn: &str, label: &str, account: &Account) -> Result<(), CantSet> {
        let dsn = web(dsn).filter(|its| {
            sentry(dsn).is_ok()
                && its.scheme() == "https"
                && its.port().is_none()
                && its.password().is_none()
        });
        let site = account.signs_in_at();
        let Some(dsn) = dsn else {
            let why = format!("{site} has no public DSN for {label}.");
            return Err(CantSet::Refused(why));
        };
        let host = dsn.host_str().unwrap_or_default();
        if account.has_or_is_above(host) {
            return Ok(());
        }
        let why = format!(
            "its DSN is at {host}, which isn't one of the hosts you agreed to. Paste it in \
             Settings, Advanced."
        );
        Err(CantSet::Refused(why))
    }
}

impl Setting for Picked {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        let id = self.extension;
        let kept = state.extensions.get(id.as_str());
        let account = kept.and_then(Kept::account);
        let account = account.ok_or(CantSet::Gone("extension"))?;
        Self::is_at(&self.dsn, &self.label, &account)?;
        let mut picked = shared::Destination {
            installation: state.installation(id.as_str()),
            signed_in_ms: state.accounts.get(&id).map_or(0, |its| its.since_ms),
            label: seen::on_one_line(&self.label),
            value: self.value.clone(),
            dsn: self.dsn.clone(),
            since_ms: now_ms,
        };
        let place = |its: &shared::Destination| {
            (its.installation.clone(), its.signed_in_ms, its.dsn.clone())
        };
        if let Some(GoesTo::Extension {
            id: was, its: had, ..
        }) = state.picked_last()
            && (was, place(&had)) == (id, place(&picked))
        {
            picked.since_ms = had.since_ms;
        }
        state.export = None;
        state.destinations = [(id, picked)].into();
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        format!("sends threads to {}", self.host())
    }
}

impl Setting for EndDestination {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        state.destinations.remove(&self.extension);
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        "stopped sending threads".to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub address: Url,
    pub headers: Vec<(HeaderName, String)>,
    pub key_in: Option<HeaderName>,
}

impl ExportTo {
    pub fn typed(address: &str, header: Option<&str>) -> Self {
        let address = address.trim().to_owned();
        if sentry(&address).is_ok() {
            return Self::Sentry { dsn: address };
        }
        let header = header.map(str::trim).filter(|it| !it.is_empty());
        Self::OpenTelemetry {
            address,
            header: header.map(str::to_owned),
        }
    }

    pub fn header(&self) -> Option<&str> {
        match self {
            Self::OpenTelemetry { header, .. } => header.as_deref(),
            Self::Sentry { .. } | Self::Unknown => None,
        }
    }

    pub fn host(&self) -> Option<String> {
        let address = self.destination().ok()?.address;
        Some(address.host_str()?.to_owned())
    }

    fn tidy(&self) -> Self {
        match self {
            Self::Sentry { dsn } => Self::Sentry {
                dsn: dsn.trim().to_owned(),
            },
            Self::OpenTelemetry { address, header } => Self::typed(address, header.as_deref()),
            Self::Unknown => Self::Unknown,
        }
    }

    pub fn destination(&self) -> Result<Destination, CantSet> {
        match self {
            Self::Sentry { dsn } => sentry(dsn),
            Self::OpenTelemetry { address, header } => {
                let mut address = web(address).ok_or_else(|| {
                    CantSet::because("That isn't an address. It starts with http:// or https://.")
                })?;
                let path = address.path().trim_end_matches('/').to_owned();
                if !path.ends_with("/traces") {
                    address.set_path(&format!("{path}{TRACES}"));
                }
                Ok(Destination {
                    address,
                    headers: vec![],
                    key_in: header.as_deref().map(header_name).transpose()?,
                })
            }
            Self::Unknown => Err(CantSet::because("Update meh to send threads there.")),
        }
    }
}

fn web(typed: &str) -> Option<Url> {
    let address = Url::parse(typed.trim()).ok()?;
    let is_web = matches!(address.scheme(), "http" | "https");
    (is_web && address.has_host()).then_some(address)
}

fn header_name(typed: &str) -> Result<HeaderName, CantSet> {
    let name = HeaderName::try_from(typed.trim());
    let name = name.map_err(|_| CantSet::because("A header is a name like Authorization."))?;
    match name == HOST || name == CONTENT_TYPE || name.as_str() == "content-length" {
        true => Err(CantSet::because(format!("meh sets {name} itself."))),
        false => Ok(name),
    }
}

fn sentry(dsn: &str) -> Result<Destination, CantSet> {
    let not_one = || {
        CantSet::because("That isn't a DSN. Find it in Sentry under Project Settings, Client Keys.")
    };
    let mut address = web(dsn).ok_or_else(not_one)?;
    let key = address.username().to_owned();
    let path = address.path().trim_end_matches('/').to_owned();
    let (before, project) = path.rsplit_once('/').ok_or_else(not_one)?;
    let is_a_project = !project.is_empty() && project.bytes().all(|it| it.is_ascii_digit());
    if key.is_empty() || !is_a_project {
        return Err(not_one());
    }
    let is_changed = address.set_username("").and(address.set_password(None));
    is_changed.map_err(|()| not_one())?;
    address.set_path(&format!("{before}/api/{project}/integration/otlp{TRACES}"));
    address.set_query(None);
    let auth = format!("sentry sentry_key={key}");
    Ok(Destination {
        address,
        headers: vec![(HeaderName::from_static(SENTRY_AUTH), auth)],
        key_in: None,
    })
}

impl Setting for SetExport {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        let to = self.to.tidy();
        to.destination()?;
        let since_ms = match state.picked_last() {
            Some(GoesTo::Yours(had)) if goes_there(&had.to, &to) => had.since_ms,
            _ => now_ms,
        };
        state.export = Some(Export { to, since_ms });
        state.destinations.clear();
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        match self.to.host() {
            Some(host) => format!("sends threads to {host}"),
            None => "sends threads elsewhere".to_owned(),
        }
    }
}

impl Setting for RemoveExport {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        state.export = None;
        state.destinations.clear();
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        "stopped sending threads".to_owned()
    }
}

#[must_use]
pub fn key_as_sent(name: &HeaderName, key: &str) -> String {
    let key = key.trim();
    match name == AUTHORIZATION && !key.contains(' ') {
        true => format!("Bearer {key}"),
        false => key.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dsn(dsn: &str) -> ExportTo {
        ExportTo::Sentry { dsn: dsn.into() }
    }

    fn otel(address: &str, header: Option<&str>) -> ExportTo {
        ExportTo::OpenTelemetry {
            address: address.into(),
            header: header.map(Into::into),
        }
    }

    #[test]
    fn a_dsn_leads_to_where_sentry_takes_traces() {
        for (typed, address) in [
            (
                "https://abc@o1.ingest.us.sentry.io/42",
                "https://o1.ingest.us.sentry.io/api/42/integration/otlp/v1/traces",
            ),
            (
                " http://abc:old@sentry.lan:9000/at/work/42/ ",
                "http://sentry.lan:9000/at/work/api/42/integration/otlp/v1/traces",
            ),
        ] {
            let its = dsn(typed).destination().unwrap();
            assert_eq!(its.address.as_str(), address);
            let [(name, auth)] = &its.headers[..] else {
                panic!("{its:?}")
            };
            assert_eq!(name.as_str(), SENTRY_AUTH);
            assert_eq!(auth, "sentry sentry_key=abc");
        }
        for typed in [
            "",
            "abc",
            "https://sentry.io/42",
            "https://abc@sentry.io",
            "https://abc@sentry.io/meh",
            "ftp://abc@sentry.io/42",
        ] {
            assert!(dsn(typed).destination().is_err(), "{typed}");
        }
    }

    #[test]
    fn an_address_gets_the_usual_path_unless_it_has_one() {
        for (typed, address) in [
            ("http://localhost:4318", "http://localhost:4318/v1/traces"),
            ("https://a.dev/otlp/", "https://a.dev/otlp/v1/traces"),
            ("https://a.dev/v1/traces", "https://a.dev/v1/traces"),
            ("https://a.dev/in/traces/", "https://a.dev/in/traces/"),
        ] {
            let its = otel(typed, None).destination().unwrap();
            assert_eq!(its.address.as_str(), address);
        }
        assert!(otel("localhost:4318", None).destination().is_err());
        let its = otel("https://a.dev", Some("X-Team")).destination().unwrap();
        assert_eq!(its.key_in.unwrap().as_str(), "x-team");
        for header in ["a b", "Host", "content-type"] {
            assert!(
                otel("https://a.dev", Some(header)).destination().is_err(),
                "{header}"
            );
        }
    }

    #[test]
    fn it_starts_again_only_when_it_goes_somewhere_else() {
        let mut state = State::default();
        let set = |state: &mut State, to: ExportTo, now_ms: u64| {
            SetExport { to, key: None }.apply(state, now_ms).unwrap();
            state.export.clone().unwrap().since_ms
        };
        let to = otel("https://a.dev", Some("x-team"));
        assert_eq!(set(&mut state, to.clone(), 5), 5);
        assert_eq!(set(&mut state, to, 9), 5);
        assert_eq!(set(&mut state, otel("https://a.dev", None), 9), 5);
        assert_eq!(set(&mut state, otel("https://b.dev", Some(" ")), 9), 9);
        assert_eq!(state.export.unwrap().to.header(), None);
    }

    #[test]
    fn a_dsn_can_be_pasted_where_an_address_goes() {
        let typed = " https://abc@sentry.lan:9000/42 ";
        let its = dsn(typed.trim());
        assert_eq!(ExportTo::typed(typed, Some("x-team")), its);
        let mut state = State::default();
        let to = otel(typed, Some("x-team"));
        SetExport { to, key: None }.apply(&mut state, 5).unwrap();
        assert_eq!(state.export.unwrap().to, its);
        for typed in ["https://a.dev/42", "https://me@a.dev/otlp", "a.dev"] {
            assert_eq!(ExportTo::typed(typed, Some(" ")), otel(typed, None));
        }
    }

    #[test]
    fn a_bare_token_gets_its_scheme() {
        let of = |key| key_as_sent(&AUTHORIZATION, key);
        assert_eq!(of(" abc "), "Bearer abc");
        assert_eq!(of("Basic abc"), "Basic abc");
        assert_eq!(key_as_sent(&HeaderName::from_static("x-a"), "k"), "k");
    }
}
