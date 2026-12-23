use crate::processes::Environment;
use axum::http::{HeaderMap, HeaderName, Method, Uri, header::AUTHORIZATION};
use meh_proto::extension::{Api, Place, Provider};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

const THE_KEY: &str = "${KEY}";

pub fn paths_of(api: Api) -> &'static [&'static str] {
    match api {
        Api::Messages => &["/v1/messages", "/v1/messages/count_tokens"],
        Api::Responses => &["/responses"],
        Api::ChatCompletions => &["/chat/completions"],
        Api::PiMessages => &["/messages"],
        Api::Gemini => &[],
    }
}

#[derive(Clone, Copy, Debug)]
pub enum KeyIn {
    Bearer,
    Header(&'static str),
}

impl KeyIn {
    pub fn header(&self) -> HeaderName {
        match self {
            Self::Bearer => AUTHORIZATION,
            Self::Header(name) => HeaderName::from_static(name),
        }
    }

    pub fn value(&self, key: &str) -> String {
        match self {
            Self::Bearer => format!("Bearer {key}"),
            Self::Header(_) => key.to_owned(),
        }
    }

    pub fn the_one_in<'a>(&self, headers: &'a HeaderMap) -> Option<&'a [u8]> {
        let mut all = headers.get_all(self.header()).iter();
        let only = all.next().filter(|_| all.next().is_none());
        only.map(|value| value.as_bytes())
    }
}

#[derive(Clone, Debug)]
pub struct ModelService {
    pub host: String,
    pub under: String,
    pub asks: Vec<(Method, String)>,
    pub may_add: &'static [&'static str],
    pub shown_in: KeyIn,
    pub sends: Vec<(HeaderName, String)>,
}

impl ModelService {
    pub fn of_its_maker(
        host: &str,
        asks: &[(Method, &str)],
        may_add: &'static [&'static str],
        key_in: KeyIn,
    ) -> Self {
        Self {
            host: host.to_owned(),
            under: String::new(),
            asks: asks
                .iter()
                .map(|(method, path)| (method.clone(), (*path).to_owned()))
                .collect(),
            may_add,
            shown_in: key_in,
            sends: vec![(key_in.header(), key_in.value(THE_KEY))],
        }
    }

    pub fn of_a_provider(
        place: &Place,
        asks: &[(Method, &str)],
        may_add: &'static [&'static str],
    ) -> Self {
        Self {
            under: place.path().to_owned(),
            ..Self::of_its_maker(place.host(), asks, may_add, KeyIn::Bearer)
        }
    }

    pub fn of_all_apis(provider: &Provider) -> Option<Self> {
        let has_paths = |(api, _): &(&Api, &Place)| !paths_of(**api).is_empty();
        let apis = provider.apis.iter().filter(has_paths);
        let host = apis.clone().next()?.1.host();
        let there = apis.filter(|(_, place)| place.host() == host);
        let asks = there.flat_map(|(api, place)| {
            let paths = paths_of(*api).iter();
            paths.map(|path| (Method::POST, format!("{}{path}", place.path())))
        });
        Some(Self {
            asks: asks.collect(),
            ..Self::of_its_maker(host, &[], &["beta"], KeyIn::Bearer)
        })
    }

    pub fn instead_of(&self, api: Api, over_https: &str) -> Option<String> {
        let at = format!("http://{}", over_https.strip_prefix("https://")?);
        let asks = |path: &str| {
            let asked = format!("{at}{path}").parse::<Uri>();
            asked.is_ok_and(|asked| {
                asked.host() == Some(&*self.host) && self.takes(&Method::POST, &asked)
            })
        };
        let paths = paths_of(api);
        (!paths.is_empty() && paths.iter().all(|path| asks(path))).then_some(at)
    }

    pub fn over_http(&self) -> String {
        format!("http://{}{}", self.host, self.under)
    }

    pub fn over_https(&self) -> String {
        format!("https://{}{}", self.host, self.under)
    }

    pub fn sent_with(&self, key: &str) -> impl Iterator<Item = (HeaderName, String)> {
        let all = self.sends.iter();
        all.map(move |(name, value)| (name.clone(), value.replace(THE_KEY, key)))
    }

    pub fn takes(&self, method: &Method, asked: &Uri) -> bool {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        let may_add = |pair: &str| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            self.may_add.contains(&name) && value.bytes().all(plain)
        };
        let path = asked.path().strip_prefix(&*self.under);
        let mut asks = self.asks.iter();
        asks.any(|(its, one)| its == method && Some(&**one) == path)
            && asked
                .query()
                .is_none_or(|query| query.split('&').all(may_add))
    }
}

pub struct ToTell<'a> {
    pub address: &'a str,
    pub placeholder: &'a str,
    pub models_file: Option<&'a Path>,
    pub headers: &'a BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Told {
    pub environment: Environment,
    pub settings: Vec<String>,
}

impl Told {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone)]
pub enum GetsToItsModels {
    Itself {
        kept_where: &'static str,
        file: &'static str,
    },
    ThroughMeh {
        service: ModelService,
        told: fn(&ToTell<'_>) -> Told,
    },
}
