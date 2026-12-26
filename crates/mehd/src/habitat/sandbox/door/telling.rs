use super::{RoomDoor, decisions::GITHUB};
use crate::{
    commands::{NO_PROXY_VARS, proxies},
    harness::model_service::{GetsToItsModels, ToTell, Told},
    processes::Environment,
};
use meh_proto::extension::Api;
use std::{collections::BTreeMap, path::Path};

const ITSELF: &str = "localhost,127.0.0.1,::1";
const USED_BY_SOME: [(&str, &str); 4] = [
    ("NODE_USE_ENV_PROXY", "1"),
    ("CARGO_NET_GIT_FETCH_WITH_CLI", "true"),
    ("GIT_HTTP_PROXY_AUTHMETHOD", "basic"),
    ("GIT_TERMINAL_PROMPT", "0"),
];
const WAYS_TO_WRITE_GITHUB: [&str; 4] = [
    "https://github.com/",
    "git@github.com:",
    "ssh://git@github.com/",
    "git://github.com/",
];

impl RoomDoor {
    pub fn proxy(&self, port: u16) -> String {
        let secret = self.inside.secret.as_ref();
        let secret = secret.map_or_else(String::new, |secret| format!("meh:{secret}@"));
        format!("http://{secret}127.0.0.1:{port}")
    }

    pub fn tells(&self, models_file: Option<&Path>, headers: &BTreeMap<String, String>) -> Told {
        match &self.inside.lodger.models {
            GetsToItsModels::Itself { .. } => Told::default(),
            GetsToItsModels::ThroughMeh { service, told } => told(&ToTell {
                address: &service.over_http(),
                placeholder: self.placeholder(),
                models_file,
                headers,
            }),
        }
    }

    pub fn models_address(&self) -> Option<String> {
        match &self.inside.lodger.models {
            GetsToItsModels::Itself { .. } => None,
            GetsToItsModels::ThroughMeh { service, .. } => Some(service.over_http()),
        }
    }

    pub fn instead_of(&self, apis: &BTreeMap<Api, String>) -> BTreeMap<Api, String> {
        let GetsToItsModels::ThroughMeh { service, .. } = &self.inside.lodger.models else {
            return BTreeMap::new();
        };
        let leads = |(api, at): (&Api, &String)| Some((*api, service.instead_of(*api, at)?));
        apis.iter().filter_map(leads).collect()
    }

    pub fn environment(&self, port: u16) -> Environment {
        let mut environment = Environment::new();
        let proxy = self.proxy(port);
        let all = proxies().map(|name| (name, &*proxy));
        let all = all.chain(NO_PROXY_VARS.map(|name| (name, ITSELF)));
        for (name, value) in all.chain(USED_BY_SOME) {
            environment.insert(name.to_owned(), value.to_owned());
        }
        let count = WAYS_TO_WRITE_GITHUB.len().to_string();
        environment.insert("GIT_CONFIG_COUNT".into(), count);
        for (at, way) in WAYS_TO_WRITE_GITHUB.iter().enumerate() {
            let instead = format!("url.http://{GITHUB}/.insteadOf");
            environment.insert(format!("GIT_CONFIG_KEY_{at}"), instead);
            environment.insert(format!("GIT_CONFIG_VALUE_{at}"), (*way).to_owned());
        }
        environment
    }
}
