use super::on_device;
use crate::processes::Environment;
use axum::http::{HeaderMap, HeaderName, Method, Uri, header::AUTHORIZATION};
use meh_proto::{
    extension::{Place, Provider},
    profile::{Account, Harness},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

const THE_KEY: &str = "${KEY}";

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
    pub asks: &'static [(Method, &'static str)],
    pub may_add: &'static [&'static str],
    pub shown_in: KeyIn,
    pub sends: Vec<(HeaderName, String)>,
}

impl ModelService {
    pub fn of_its_maker(
        host: &str,
        asks: &'static [(Method, &'static str)],
        may_add: &'static [&'static str],
        key_in: KeyIn,
    ) -> Self {
        Self {
            host: host.to_owned(),
            under: String::new(),
            asks,
            may_add,
            shown_in: key_in,
            sends: vec![(key_in.header(), key_in.value(THE_KEY))],
        }
    }

    pub fn of_a_provider(
        place: &Place,
        asks: &'static [(Method, &'static str)],
        may_add: &'static [&'static str],
    ) -> Self {
        Self {
            under: place.path().to_owned(),
            ..Self::of_its_maker(place.host(), asks, may_add, KeyIn::Bearer)
        }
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
        asks.any(|(its, one)| its == method && Some(*one) == path)
            && asked
                .query()
                .is_none_or(|query| query.split('&').all(may_add))
    }
}

pub struct ToTell<'a> {
    pub address: &'a str,
    pub placeholder: &'a str,
    pub models_file: Option<&'a Path>,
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

pub fn gets_to_its_models(
    of: Harness,
    account: &Account,
    provider: Option<&Provider>,
) -> Option<GetsToItsModels> {
    on_device(of).gets_to_its_models(account, provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{id::KeyId, profile::InASandbox};
    use serde_json::json;

    fn takes(of: Harness, method: Method, asked: &str) -> bool {
        let its = gets_to_its_models(of, &Account::key("sk-1234"), None);
        let Some(GetsToItsModels::ThroughMeh { service, .. }) = its else {
            panic!("meh handles a key for {of:?}");
        };
        service.takes(&method, &asked.parse().unwrap())
    }

    fn a_provider() -> Provider {
        let at = |path: &str| json!({"at": format!("https://models.acme.dev{path}")});
        let its = json!({
            "apis": {"messages": at("/api"), "responses": at("/api/v1")},
            "models": at("/api/v1/models"),
            "check": at("/api/v1/key"),
        });
        serde_json::from_value(its).unwrap()
    }

    #[test]
    fn a_provider_is_only_asked_for_answers_and_where_it_says() {
        let (provider, key) = (a_provider(), KeyId::made_at(1));
        let account = Account::at_provider("acme", key, "sk-1234");
        for (of, at, path) in [
            (Harness::ClaudeCode, "/api", "/v1/messages"),
            (Harness::Codex, "/api/v1", "/responses"),
        ] {
            let its = gets_to_its_models(of, &account, Some(&provider));
            let Some(GetsToItsModels::ThroughMeh { service, .. }) = its else {
                panic!("meh handles a provider's key for {of:?}");
            };
            assert_eq!(service.over_https(), format!("https://models.acme.dev{at}"));
            let takes = |path: &str| service.takes(&Method::POST, &path.parse().unwrap());
            assert!(takes(&format!("{at}{path}")));
            assert!(!takes("/api/v1/keys") && !takes("/api/v1/models"));
        }
        assert!(gets_to_its_models(Harness::Codex, &account, None).is_none());
    }

    #[test]
    fn a_service_under_a_path_takes_nothing_beside_it() {
        let service = ModelService {
            under: "/api".to_owned(),
            ..ModelService::of_its_maker(
                "models.acme.dev",
                &[(Method::POST, "/v1/messages")],
                &[],
                KeyIn::Bearer,
            )
        };
        let takes = |asked: &str| service.takes(&Method::POST, &asked.parse().unwrap());
        assert_eq!(service.over_http(), "http://models.acme.dev/api");
        assert!(takes("/api/v1/messages"));
        for odd in [
            "/v1/messages",
            "/api/api/v1/messages",
            "/apiv1/messages",
            "/api/v1/keys",
        ] {
            assert!(!takes(odd), "{odd}");
        }
    }

    #[test]
    fn only_what_is_for_models_is_taken_and_only_as_its_written() {
        let claude = |asked: &str| takes(Harness::ClaudeCode, Method::POST, asked);
        assert!(claude("/v1/messages?beta=true") && claude("/v1/messages/count_tokens"));
        for odd in [
            "/v1/files",
            "/v1/messages/",
            "/v1/messages/batches",
            "//v1/messages",
            "/v1/%6dessages",
            "/v1/messages/../files",
            "/v1/messages/%2e%2e/files",
            "/v1/messages;x",
            "/V1/messages",
            "/v1/messages?beta=true&key=mine",
            "/v1/messages?beta=%74rue",
        ] {
            assert!(!claude(odd), "{odd}");
        }
        assert!(!takes(Harness::ClaudeCode, Method::GET, "/v1/messages"));
        let codex = |method, asked: &str| takes(Harness::Codex, method, asked);
        assert!(codex(Method::GET, "/v1/models?client_version=0.177.1"));
        assert!(codex(Method::GET, "/v1/responses") && codex(Method::POST, "/v1/responses"));
        for odd in ["/v1/files", "/v1/responses/resp_1", "/v1/vector_stores"] {
            assert!(
                !codex(Method::POST, odd) && !codex(Method::GET, odd),
                "{odd}"
            );
        }
    }

    #[test]
    fn meh_never_handles_a_claude_subscription() {
        let person = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let its = gets_to_its_models(Harness::ClaudeCode, &person, None);
        assert!(matches!(its, Some(GetsToItsModels::Itself { .. })));
        assert!(gets_to_its_models(Harness::Codex, &person, None).is_none());
        let there = Account::on_device("bedrock");
        assert!(gets_to_its_models(Harness::ClaudeCode, &there, None).is_none());
    }

    #[test]
    fn the_apps_and_the_device_agree_on_which_accounts_can_be_in_a_sandbox() {
        let accounts = [
            Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            },
            Account::key("sk-1234"),
            Account::ChatGpt {
                id: "team".into(),
                email: None,
            },
            Account::on_device("bedrock"),
            Account::at_provider("acme", KeyId::made_at(1), "sk-1234"),
        ];
        let provider = a_provider();
        for of in Harness::ALL {
            for account in &accounts {
                let says = match gets_to_its_models(of, account, Some(&provider)) {
                    Some(GetsToItsModels::Itself { .. }) => InASandbox::SignsInApart,
                    Some(GetsToItsModels::ThroughMeh { .. }) => InASandbox::ThroughMeh,
                    None => InASandbox::CantRun,
                };
                assert_eq!(of.in_a_sandbox(account), says, "{of:?} with {account:?}");
            }
        }
    }
}
