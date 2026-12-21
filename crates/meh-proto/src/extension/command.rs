use super::{account::host_of, is_name, program::is_exact_version};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{collections::BTreeMap, fmt::Write as _};

const DOOR: &str = "${DOOR}";
const KEY: &str = "${KEY}";
const FILES: &str = "${FILES}";
const LONGEST: usize = 500;
const SYSTEMS: [&str; 4] = ["linux-x64", "linux-arm64", "darwin-x64", "darwin-arm64"];
const MEHS_OWN: &str = "MEH_";
const PAST_THE_DOOR: &str = "no_proxy";

pub type Commands = BTreeMap<String, Command>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Said")]
pub struct Command {
    version: String,
    get: BTreeMap<String, Download>,
    env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub url: String,
    pub sha256: String,
}

pub struct FilledIn<'a> {
    pub door: &'a str,
    pub key: &'a str,
    pub files: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    version: String,
    get: BTreeMap<String, Download>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

impl TryFrom<Said> for Command {
    type Error = String;

    fn try_from(Said { version, get, env }: Said) -> Result<Self, String> {
        let refused = |why: String| Err(format!("commands: {why}"));
        if !is_exact_version(&version) {
            return refused("version needs an exact one, such as 1.2.3".to_owned());
        }
        if get.is_empty() {
            return refused("get says where it is for each system".to_owned());
        }
        for (system, Download { url, sha256 }) in &get {
            if !SYSTEMS.contains(&system.as_str()) {
                let all = SYSTEMS.join(", ");
                return refused(format!("{system} isn't a system. They're {all}"));
            }
            if let Err(why) = host_of(url) {
                return refused(format!("url {why}"));
            }
            if !is_a_hash(sha256) {
                return refused(format!("{system} needs the sha256 of its file"));
            }
        }
        for (name, value) in &env {
            if !is_variable(name) {
                return refused(format!("{name} can't be set in env"));
            }
            if value.len() > LONGEST || value.chars().any(char::is_control) {
                return refused(format!("{name} can't have that value"));
            }
            if [DOOR, KEY, FILES]
                .iter()
                .fold(value.clone(), |rest, it| rest.replace(it, ""))
                .contains("${")
            {
                return refused(format!("meh fills in only {DOOR}, {KEY} and {FILES}"));
            }
        }
        Ok(Self { version, get, env })
    }
}

impl Command {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn download(&self, system: &str) -> Option<&Download> {
        self.get.get(system)
    }

    pub fn env(&self, with: &FilledIn) -> BTreeMap<String, String> {
        let filled = self.env.iter().map(|(name, value)| {
            let value = value.replace(DOOR, with.door).replace(KEY, with.key);
            (name.clone(), value.replace(FILES, with.files))
        });
        filled.collect()
    }

    pub fn mark(&self) -> String {
        let said = serde_json::to_vec(self).unwrap_or_default();
        let sum = Sha256::digest(said);
        sum.iter().take(8).fold(String::new(), |mut mark, byte| {
            let _ = write!(mark, "{byte:02x}");
            mark
        })
    }
}

pub(super) fn are_named(commands: &Commands) -> Result<(), String> {
    match commands.keys().find(|name| !is_name(name)) {
        Some(name) => Err(format!(
            "commands: {name} can only have lowercase letters, digits and hyphens"
        )),
        None => Ok(()),
    }
}

fn is_a_hash(text: &str) -> bool {
    let is_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    text.len() == 64 && text.bytes().all(is_hex)
}

fn is_variable(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let is_mehs = name.starts_with(MEHS_OWN) || name.eq_ignore_ascii_case(PAST_THE_DOOR);
    !is_mehs && name.starts_with(|c: char| !c.is_ascii_digit()) && name.bytes().all(is_fine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn said() -> Value {
        json!({
            "version": "4.8.0",
            "get": {"linux-x64": {"url": "https://acme.dev/acme%404.8.0", "sha256": "0a".repeat(32)}},
            "env": {"http_proxy": "${DOOR}", "ACME_TOKEN": "${KEY}", "ACME_HOME": "${FILES}/a"},
        })
    }

    fn with(field: &str, value: Value) -> Result<Command, String> {
        let mut said = said();
        said[field] = value;
        serde_json::from_value(said).map_err(|error| error.to_string())
    }

    #[test]
    fn it_says_where_it_is_and_what_its_started_with() {
        let it: Command = serde_json::from_value(said()).unwrap();
        assert_eq!(it.version(), "4.8.0");
        let url = &it.download("linux-x64").unwrap().url;
        assert_eq!(url, "https://acme.dev/acme%404.8.0");
        assert!(it.download("darwin-x64").is_none());
        let env = it.env(&FilledIn {
            door: "http://meh:k@127.0.0.1:1",
            key: "k",
            files: "/f",
        });
        let env: Vec<_> = env.iter().map(|(name, its)| (&**name, &**its)).collect();
        let filled = [
            ("ACME_HOME", "/f/a"),
            ("ACME_TOKEN", "k"),
            ("http_proxy", "http://meh:k@127.0.0.1:1"),
        ];
        assert_eq!(env, filled);
        let again = serde_json::to_value(&it).unwrap();
        assert_eq!(serde_json::from_value::<Command>(again).unwrap(), it);
        let newer = with("version", json!("4.9.0")).unwrap();
        assert_ne!(newer.mark(), it.mark());
    }

    #[test]
    fn what_this_meh_cant_do_is_refused() {
        let get = |system: &str, url: &str, sum: &str| json!({system: {"url": url, "sha256": sum}});
        let (at, sum) = ("https://acme.dev/a", &*"0a".repeat(32));
        let mut archive = get("linux-x64", at, sum);
        archive["linux-x64"]["file"] = json!("bin/acme");
        for (field, value, why) in [
            ("version", json!("4.8"), "exact"),
            ("version", json!("latest"), "exact"),
            ("get", json!({}), "for each system"),
            ("get", get("windows-x64", at, sum), "isn't a system"),
            (
                "get",
                get("linux-x64", "http://acme.dev/a", sum),
                "whole address",
            ),
            ("get", get("linux-x64", at, "0A"), "sha256"),
            ("get", archive, "unknown field `file`"),
            ("files", json!({"a": "b"}), "unknown field `files`"),
            ("env", json!({"A": "${SOCKET}"}), "fills in only"),
            ("env", json!({"A": "${FOLDER}"}), "fills in only"),
            ("env", json!({"A": "a\nb"}), "that value"),
            ("env", json!({"1A": "b"}), "can't be set"),
            ("env", json!({"MEH_KEY": "b"}), "can't be set"),
            ("env", json!({"NO_PROXY": "*"}), "can't be set"),
        ] {
            let refused = with(field, value.clone()).unwrap_err();
            assert!(refused.contains(why), "{field} {value}: {refused}");
        }
        let it: Command = serde_json::from_value(said()).unwrap();
        assert!(are_named(&[("acme".to_owned(), it.clone())].into()).is_ok());
        assert!(are_named(&[("../acme".to_owned(), it)].into()).is_err());
    }
}
