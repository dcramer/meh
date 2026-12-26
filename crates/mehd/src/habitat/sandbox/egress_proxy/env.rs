use super::{EgressProxy, policy::GITHUB};
use crate::{
    commands::{NO_PROXY_VARS, proxies},
    harness::model_service::{GetsToItsModels, ToTell, Told},
    processes::Environment,
};
use meh_proto::extension::Api;
use std::{collections::BTreeMap, path::Path};

const LOOPBACK_NO_PROXY: &str = "localhost,127.0.0.1,::1";
const TOOL_PROXY_ENV: [(&str, &str); 4] = [
    ("NODE_USE_ENV_PROXY", "1"),
    ("CARGO_NET_GIT_FETCH_WITH_CLI", "true"),
    ("GIT_HTTP_PROXY_AUTHMETHOD", "basic"),
    ("GIT_TERMINAL_PROMPT", "0"),
];
const GITHUB_REMOTE_PREFIXES: [&str; 4] = [
    "https://github.com/",
    "git@github.com:",
    "ssh://git@github.com/",
    "git://github.com/",
];

impl EgressProxy {
    pub fn proxy_url(&self, port: u16) -> String {
        let secret = self.state.secret.as_ref();
        let secret = secret.map_or_else(String::new, |secret| format!("meh:{secret}@"));
        format!("http://{secret}127.0.0.1:{port}")
    }

    pub fn model_config(
        &self,
        models_file: Option<&Path>,
        headers: &BTreeMap<String, String>,
    ) -> Told {
        match &self.state.config.models {
            GetsToItsModels::Itself { .. } => Told::default(),
            GetsToItsModels::ThroughMeh { service, told } => told(&ToTell {
                address: &service.over_http(),
                placeholder: self.placeholder(),
                models_file,
                headers,
            }),
        }
    }

    pub fn models_base_url(&self) -> Option<String> {
        match &self.state.config.models {
            GetsToItsModels::Itself { .. } => None,
            GetsToItsModels::ThroughMeh { service, .. } => Some(service.over_http()),
        }
    }

    pub fn rewrite_provider_apis(&self, apis: &BTreeMap<Api, String>) -> BTreeMap<Api, String> {
        let GetsToItsModels::ThroughMeh { service, .. } = &self.state.config.models else {
            return BTreeMap::new();
        };
        let rewrite = |(api, url): (&Api, &String)| Some((*api, service.instead_of(*api, url)?));
        apis.iter().filter_map(rewrite).collect()
    }

    pub fn environment(&self, port: u16) -> Environment {
        let mut environment = Environment::new();
        let proxy = self.proxy_url(port);
        let all = proxies().map(|name| (name, &*proxy));
        let all = all.chain(NO_PROXY_VARS.map(|name| (name, LOOPBACK_NO_PROXY)));
        for (name, value) in all.chain(TOOL_PROXY_ENV) {
            environment.insert(name.to_owned(), value.to_owned());
        }
        let count = GITHUB_REMOTE_PREFIXES.len().to_string();
        environment.insert("GIT_CONFIG_COUNT".into(), count);
        for (index, prefix) in GITHUB_REMOTE_PREFIXES.iter().enumerate() {
            let instead = format!("url.http://{GITHUB}/.insteadOf");
            environment.insert(format!("GIT_CONFIG_KEY_{index}"), instead);
            environment.insert(format!("GIT_CONFIG_VALUE_{index}"), (*prefix).to_owned());
        }
        environment
    }
}
