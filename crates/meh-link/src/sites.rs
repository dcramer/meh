use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const ENCRYPTED: u16 = 443;
const LONGEST_NAME: usize = 253;
const LONGEST_LABEL: usize = 63;
const ANY_UNDER: &str = "*.";

pub fn is_a_name(host: &str) -> bool {
    let is_a_label = |label: &str| {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
        !label.is_empty() && label.len() <= LONGEST_LABEL && label.bytes().all(plain)
    };
    let begins_with_a_letter = |last: &str| last.starts_with(|it: char| it.is_ascii_alphabetic());
    host.len() <= LONGEST_NAME
        && host.split('.').all(is_a_label)
        && host
            .rsplit_once('.')
            .is_some_and(|(_, last)| begins_with_a_letter(last))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct HostPattern(String);

impl From<String> for HostPattern {
    fn from(text: String) -> Self {
        Self(text.to_ascii_lowercase())
    }
}

impl From<&str> for HostPattern {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<HostPattern> for String {
    fn from(pattern: HostPattern) -> Self {
        pattern.0
    }
}

impl HostPattern {
    pub fn matches(&self, host: &str) -> bool {
        if !is_a_name(host) {
            return false;
        }
        let Some(all) = self.0.strip_prefix(ANY_UNDER) else {
            return self.0.eq_ignore_ascii_case(host);
        };
        let host = host.to_ascii_lowercase();
        let left = host.strip_suffix(all).filter(|_| is_a_name(all));
        left.is_some_and(|left| left.len() > 1 && left.ends_with('.'))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value", into = "Value")]
pub enum Reach {
    Tunnel,
    Unknown(Value),
}

impl Default for Reach {
    fn default() -> Self {
        Self::Unknown(Value::Null)
    }
}

fn tunnel() -> Value {
    json!({"kind": "tunnel"})
}

impl From<Value> for Reach {
    fn from(said: Value) -> Self {
        match said == tunnel() {
            true => Self::Tunnel,
            false => Self::Unknown(said),
        }
    }
}

impl From<Reach> for Value {
    fn from(reach: Reach) -> Self {
        match reach {
            Reach::Tunnel => tunnel(),
            Reach::Unknown(said) => said,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub host: HostPattern,
    #[serde(default)]
    pub reach: Reach,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<u16>,
}

impl Site {
    pub fn tunnelled(host: &str) -> Self {
        Self {
            host: host.into(),
            reach: Reach::Tunnel,
            ports: vec![],
        }
    }

    fn lets(&self, port: u16) -> bool {
        match &*self.ports {
            [] => port == ENCRYPTED,
            ports => ports.contains(&port),
        }
    }

    fn read(said: Value) -> Option<Self> {
        let host = said["host"].as_str()?.into();
        let read = serde_json::from_value(said.clone());
        Some(read.unwrap_or(Self {
            host,
            reach: Reach::Unknown(said),
            ports: vec![],
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    Tunnel,
    NotListed,
    AnotherPort,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<Value>", into = "Vec<Site>")]
pub struct Sites(Vec<Site>);

impl From<Vec<Value>> for Sites {
    fn from(all: Vec<Value>) -> Self {
        Self(all.into_iter().filter_map(Site::read).collect())
    }
}

impl From<Vec<Site>> for Sites {
    fn from(all: Vec<Site>) -> Self {
        Self(all)
    }
}

impl From<Sites> for Vec<Site> {
    fn from(sites: Sites) -> Self {
        sites.0
    }
}

pub struct Usual {
    pub host: &'static str,
    pub why: &'static str,
    pub sends_things_out: Option<&'static str>,
}

const ONLY_READ: Option<&str> = None;

pub const USUAL: [Usual; 7] = [
    Usual {
        host: "registry.npmjs.org",
        why: "npm, pnpm and Bun get packages here",
        sends_things_out: Some("anybody can publish a package, with a token of their own"),
    },
    Usual {
        host: "index.crates.io",
        why: "Cargo looks crates up here",
        sends_things_out: ONLY_READ,
    },
    Usual {
        host: "static.crates.io",
        why: "Cargo downloads crates here",
        sends_things_out: ONLY_READ,
    },
    Usual {
        host: "pypi.org",
        why: "pip and uv look Python packages up here",
        sends_things_out: ONLY_READ,
    },
    Usual {
        host: "files.pythonhosted.org",
        why: "pip and uv download Python packages here",
        sends_things_out: ONLY_READ,
    },
    Usual {
        host: "proxy.golang.org",
        why: "Go gets modules and its own newer versions here",
        sends_things_out: Some("it asks the server a module's name points to"),
    },
    Usual {
        host: "sum.golang.org",
        why: "Go checks modules here",
        sends_things_out: Some("it asks the server a module's name points to"),
    },
];

impl Sites {
    pub fn usual() -> Self {
        Self(USUAL.iter().map(|its| Site::tunnelled(its.host)).collect())
    }

    pub fn says(&self, host: &str, port: u16) -> Says {
        let its: Vec<_> = self.0.iter().filter(|it| it.host.matches(host)).collect();
        if its.is_empty() {
            return Says::NotListed;
        }
        if its.iter().any(|it| it.reach != Reach::Tunnel) {
            return Says::Unknown;
        }
        match its.iter().any(|it| it.lets(port)) {
            true => Says::Tunnel,
            false => Says::AnotherPort,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(all: Value) -> Sites {
        serde_json::from_value(all).unwrap()
    }

    #[test]
    fn a_pattern_is_one_name_or_all_under_one() {
        let is = |pattern: &str, host: &str| HostPattern::from(pattern).matches(host);
        assert!(is("crates.io", "crates.io") && is("Crates.IO", "crates.io"));
        assert!(!is("crates.io", "index.crates.io") && !is("crates.io", "evilcrates.io"));
        assert!(is("*.crates.io", "index.crates.io") && is("*.crates.io", "a.b.crates.io"));
        assert!(!is("*.crates.io", "crates.io") && !is("*.crates.io", "evilcrates.io"));
        for all in ["*", "*.", "*.io", "**.crates.io", "*.*.io", "", "."] {
            assert!(!is(all, "index.crates.io"), "{all}");
        }
    }

    #[test]
    fn an_address_or_an_odd_name_is_never_on_the_list() {
        for odd in [
            "127.0.0.1",
            "0x7f.0.0.0x1",
            "2130706433",
            "[::1]",
            "::1",
            "localhost",
            "crates.io.",
            ".crates.io",
            "crates..io",
            "crates.io:443",
            "me@crates.io",
            "crates.io\0.evil.example",
            "crates.io/",
            "crätes.io",
            "",
        ] {
            assert!(!is_a_name(odd), "{odd}");
            let sites = Sites::from(vec![Site::tunnelled(odd)]);
            assert_eq!(sites.says(odd, 443), Says::NotListed, "{odd}");
        }
    }

    #[test]
    fn only_the_encrypted_port_unless_a_site_says_so() {
        let sites = read(json!([
            {"host": "crates.io", "reach": {"kind": "tunnel"}},
            {"host": "acme.dev", "reach": {"kind": "tunnel"}, "ports": [8443]},
        ]));
        assert_eq!(sites.says("crates.io", 443), Says::Tunnel);
        assert_eq!(sites.says("crates.io", 80), Says::AnotherPort);
        assert_eq!(sites.says("acme.dev", 8443), Says::Tunnel);
        assert_eq!(sites.says("acme.dev", 443), Says::AnotherPort);
    }

    #[test]
    fn what_a_device_doesnt_know_refuses_only_that_site() {
        let rules = json!({"kind": "requests", "rules": [{"method": "GET"}]});
        let all = json!([
            {"host": "crates.io", "reach": {"kind": "tunnel"}, "added_later": true},
            {"host": "rules.dev", "reach": rules},
            {"host": "narrow.dev", "reach": {"kind": "tunnel", "only": "GET"}},
            {"host": "silent.dev"},
            {"host": "ports.dev", "reach": {"kind": "tunnel"}, "ports": "all"},
            {"host": {"is": "acme.dev"}},
            "acme.dev",
        ]);
        let sites = read(all);
        assert_eq!(sites.says("crates.io", 443), Says::Tunnel);
        for unknown in ["rules.dev", "narrow.dev", "silent.dev", "ports.dev"] {
            assert_eq!(sites.says(unknown, 443), Says::Unknown, "{unknown}");
        }
        assert_eq!(sites.says("acme.dev", 443), Says::NotListed);
        let again = serde_json::to_value(&sites).unwrap();
        assert_eq!(again[1]["reach"], rules, "it's passed on as it was");
        assert_eq!(read(again), sites);
    }

    #[test]
    fn a_wider_rule_never_opens_what_an_unknown_one_is_about() {
        let sites = read(json!([
            {"host": "*.acme.dev", "reach": {"kind": "tunnel"}},
            {"host": "api.acme.dev", "reach": {"kind": "requests"}},
        ]));
        assert_eq!(sites.says("www.acme.dev", 443), Says::Tunnel);
        assert_eq!(sites.says("api.acme.dev", 443), Says::Unknown);
    }

    #[test]
    fn the_usual_ones_can_be_reached_and_say_what_they_are_for() {
        let sites = Sites::usual();
        for its in USUAL {
            assert_eq!(sites.says(its.host, 443), Says::Tunnel, "{}", its.host);
            assert!(!its.why.is_empty());
        }
        assert_eq!(
            sites.says("crates.io", 443),
            Says::NotListed,
            "it takes uploads"
        );
        assert_eq!(sites.says("upload.pypi.org", 443), Says::NotListed);
        assert_eq!(read(serde_json::to_value(&sites).unwrap()), sites);
    }
}
