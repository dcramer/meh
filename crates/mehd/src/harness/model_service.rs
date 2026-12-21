use super::on_device;
use crate::processes::Environment;
use axum::http::{HeaderMap, HeaderName, Method, Uri, header::AUTHORIZATION};
use meh_proto::profile::{Account, Harness};
use serde::{Deserialize, Serialize};
use std::path::Path;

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

pub struct ModelService {
    pub host: &'static str,
    pub beside_it: &'static [&'static str],
    pub asks: &'static [(Method, &'static str)],
    pub may_add: &'static [&'static str],
    pub key_in: KeyIn,
}

impl ModelService {
    pub fn over_http(&self) -> String {
        format!("http://{}", self.host)
    }

    pub fn takes(&self, method: &Method, asked: &Uri) -> bool {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        let may_add = |pair: &str| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            self.may_add.contains(&name) && value.bytes().all(plain)
        };
        let mut asks = self.asks.iter();
        asks.any(|(its, path)| its == method && *path == asked.path())
            && asked
                .query()
                .is_none_or(|query| query.split('&').all(may_add))
    }

    pub fn is_at(&self, host: &str) -> bool {
        [self.host]
            .iter()
            .chain(self.beside_it)
            .any(|its| is_or_is_under(host, its))
    }
}

pub fn is_or_is_under(host: &str, name: &str) -> bool {
    let left = host.strip_suffix(name);
    left.is_some_and(|left| left.is_empty() || left.ends_with('.'))
}

pub struct ToTell<'a> {
    pub placeholder: &'a str,
    pub models_file: Option<&'a Path>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Told {
    pub environment: Environment,
    pub settings: Vec<String>,
}

pub struct OwnSignIn {
    pub hosts: &'static [&'static str],
    pub kept_where: &'static str,
}

impl Told {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy)]
pub enum GetsToItsModels {
    Itself(&'static OwnSignIn),
    ThroughMeh {
        service: &'static ModelService,
        told: fn(&ToTell<'_>) -> Told,
    },
}

pub fn gets_to_its_models(of: Harness, account: &Account) -> Option<GetsToItsModels> {
    on_device(of).gets_to_its_models(account)
}

pub fn is_a_model_service(host: &str) -> bool {
    let all = Harness::ALL.into_iter();
    all.filter_map(|of| on_device(of).model_service())
        .any(|service| service.is_at(host))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn takes(of: Harness, method: Method, asked: &str) -> bool {
        let service = on_device(of).model_service().unwrap();
        service.takes(&method, &asked.parse().unwrap())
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
    fn every_name_of_a_service_is_known_as_one() {
        for host in [
            "api.anthropic.com",
            "api.openai.com",
            "eu.api.openai.com",
            "chatgpt.com",
            "ab.chatgpt.com",
        ] {
            assert!(is_a_model_service(host), "{host}");
        }
        for host in ["crates.io", "notapi.openai.com", "chatgpt.com.evil.example"] {
            assert!(!is_a_model_service(host), "{host}");
        }
    }

    #[test]
    fn meh_never_handles_a_claude_subscription() {
        let person = Account::Subscription {
            email: None,
            plan: None,
        };
        let its = gets_to_its_models(Harness::ClaudeCode, &person);
        assert!(matches!(its, Some(GetsToItsModels::Itself(_))));
        assert!(gets_to_its_models(Harness::Codex, &person).is_none());
        let there = Account::on_device("bedrock");
        assert!(gets_to_its_models(Harness::ClaudeCode, &there).is_none());
    }
}
