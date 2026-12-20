use super::{Hidden, endpoint::endpoint};
use crate::shared::{
    Export, ExportTo, State,
    setting::{CantSet, Setting},
};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HOST, HeaderName};
use serde::{Deserialize, Serialize};
use url::Url;

const TRACES: &str = "/v1/traces";
const SENTRY_AUTH: &str = "x-sentry-auth";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetExport {
    pub to: ExportTo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Hidden>,
}

endpoint!(SetExport: PUT "/v2/export" (), Admin => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveExport {}

endpoint!(RemoveExport: DELETE "/v2/export" (), Admin => ());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TryExport {}

endpoint!(TryExport: POST "/v2/export/try" (), Admin => ());

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub address: Url,
    pub headers: Vec<(HeaderName, String)>,
    pub key_in: Option<HeaderName>,
}

impl ExportTo {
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
        let typed = |text: &String| text.trim().to_owned();
        match self {
            Self::Sentry { dsn } => Self::Sentry { dsn: typed(dsn) },
            Self::OpenTelemetry { address, header } => Self::OpenTelemetry {
                address: typed(address),
                header: header.as_ref().map(typed).filter(|it| !it.is_empty()),
            },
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
        let address = to.destination()?.address;
        let goes_there = |had: &&Export| {
            let its = had.to.destination();
            its.is_ok_and(|its| its.address == address)
        };
        let had = state.export.as_ref().filter(goes_there);
        let since_ms = had.map_or(now_ms, |had| had.since_ms);
        state.export = Some(Export { to, since_ms });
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
    fn a_bare_token_gets_its_scheme() {
        let of = |key| key_as_sent(&AUTHORIZATION, key);
        assert_eq!(of(" abc "), "Bearer abc");
        assert_eq!(of("Basic abc"), "Basic abc");
        assert_eq!(key_as_sent(&HeaderName::from_static("x-a"), "k"), "k");
    }
}
