pub mod proxy;
pub mod shell;
pub mod stand_in;
mod upstream;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const METHOD: &str = "command";
pub const PAST_THE_DOOR: [&str; 2] = ["no_proxy", "NO_PROXY"];
const OVER_HTTP: [&str; 2] = ["http_proxy", "HTTP_PROXY"];
const OVER_HTTPS: [&str; 2] = ["https_proxy", "HTTPS_PROXY"];
const FOR_ALL: [&str; 2] = ["all_proxy", "ALL_PROXY"];

pub fn proxies() -> impl Iterator<Item = &'static str> {
    [OVER_HTTP, OVER_HTTPS, FOR_ALL].into_iter().flatten()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskToRun {
    pub name: String,
    #[serde(default)]
    pub around: Around,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub program: String,
    pub environment: BTreeMap<String, String>,
    pub port: u16,
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Around {
    pub http: Option<String>,
    pub https: Option<String>,
    pub no: Option<String>,
}

impl Around {
    pub fn of(variable: impl Fn(&str) -> Option<String>) -> Self {
        let first = |names: [&str; 2]| {
            let mut found = names.into_iter().filter_map(&variable);
            found.find(|value| !value.is_empty())
        };
        let any = first(FOR_ALL);
        Self {
            http: first(OVER_HTTP).or_else(|| any.clone()),
            https: first(OVER_HTTPS).or(any),
            no: first(PAST_THE_DOOR),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn somebodys_own_proxy_is_read_the_way_tools_do() {
        let around = |all: &[(&str, &str)]| {
            let all: BTreeMap<_, _> = all.iter().copied().collect();
            Around::of(|name| all.get(name).map(|&value| value.to_owned()))
        };
        let own = around(&[
            ("HTTP_PROXY", "http://big"),
            ("http_proxy", "http://small"),
            ("ALL_PROXY", "socks5://all"),
            ("no_proxy", ""),
            ("NO_PROXY", "local.dev"),
        ]);
        let some = |value: &str| Some(value.to_owned());
        assert_eq!(own.http, some("http://small"));
        assert_eq!(own.https, some("socks5://all"));
        assert_eq!(own.no, some("local.dev"));
        assert_eq!(around(&[]), Around::default());
    }
}
