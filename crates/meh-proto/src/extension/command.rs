use super::{account::host_of, is_name, program::is_exact_version};
use crate::system::System;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{collections::BTreeMap, fmt::Write as _};

const DOOR: &str = "${DOOR}";
const SOCKET: &str = "${SOCKET}";
const KEY: &str = "${KEY}";
const FILES: &str = "${FILES}";
const LONGEST: usize = 500;
const LONGEST_FILE: usize = 100;
const MEHS_OWN: &str = "MEH_";
const PAST_THE_DOOR: &str = "no_proxy";

pub type Commands = BTreeMap<String, Command>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Said")]
pub struct Command {
    version: String,
    get: BTreeMap<String, Download>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
    env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub url: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packed<'a> {
    TarGz(&'a str),
    Zip(&'a str),
    Gz,
}

impl Download {
    pub fn packed(&self) -> Option<Packed<'_>> {
        let file = self.file.as_deref();
        match &self.url {
            url if is_a_tar(url) => file.map(Packed::TarGz),
            url if url.ends_with(".zip") => file.map(Packed::Zip),
            url if url.ends_with(".gz") => Some(Packed::Gz),
            _ => None,
        }
    }

    fn is_one_program(&self) -> Result<(), &'static str> {
        let is_an_archive = is_a_tar(&self.url) || self.url.ends_with(".zip");
        match &self.file {
            None if is_an_archive => Err("file says which one to take from its archive"),
            None => Ok(()),
            Some(_) if !is_an_archive => Err("file is only for a .tar.gz, .tgz or .zip"),
            Some(file) if is_a_path(file) => Ok(()),
            Some(_) => Err("file isn't a path in its archive"),
        }
    }
}

fn is_a_tar(url: &str) -> bool {
    url.ends_with(".tar.gz") || url.ends_with(".tgz")
}

pub struct FilledIn<'a> {
    pub door: &'a str,
    pub socket: &'a str,
    pub key: &'a str,
    pub files: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    version: String,
    get: BTreeMap<String, Download>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

pub(super) fn are_downloads(get: &BTreeMap<String, Download>) -> Result<(), String> {
    if get.is_empty() {
        return Err("get says where it is for each system".to_owned());
    }
    for (system, download) in get {
        let Download { url, sha256, .. } = download;
        if System::named(system).is_none() {
            let all = System::ALL.map(System::name).join(", ");
            return Err(format!("{system} isn't a system. They're {all}"));
        }
        host_of(url).map_err(|why| format!("url {why}"))?;
        if !is_a_hash(sha256) {
            return Err(format!("{system} needs the sha256 of its file"));
        }
        let is_one = download.is_one_program();
        is_one.map_err(|why| format!("{system}: {why}"))?;
    }
    Ok(())
}

impl TryFrom<Said> for Command {
    type Error = String;

    fn try_from(said: Said) -> Result<Self, String> {
        let Said {
            version,
            get,
            files,
            env,
        } = said;
        let refused = |why: String| Err(format!("commands: {why}"));
        if !is_exact_version(&version) {
            return refused("version needs an exact one, such as 1.2.3".to_owned());
        }
        are_downloads(&get).map_err(|why| format!("commands: {why}"))?;
        for (name, text) in &files {
            if !is_a_path(name) {
                return refused(format!("files: {name:?} isn't a path in ${{FILES}}"));
            }
            let is_in_it =
                |it: &String| it.strip_prefix(name).is_some_and(|it| it.starts_with('/'));
            if files.keys().any(is_in_it) {
                return refused(format!("files: {name} can't be a folder too"));
            }
            let is_fine = |c: char| !c.is_control() || matches!(c, '\n' | '\t');
            if !text.chars().all(is_fine) {
                return refused(format!("files: {name} isn't text"));
            }
            is_all_filled_in(text)?;
        }
        for (name, value) in &env {
            if !is_variable(name) {
                return refused(format!("{name} can't be set in env"));
            }
            if value.len() > LONGEST || value.chars().any(char::is_control) {
                return refused(format!("{name} can't have that value"));
            }
            is_all_filled_in(value)?;
        }
        Ok(Self {
            version,
            get,
            files,
            env,
        })
    }
}

impl Command {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn download(&self, system: System) -> Option<&Download> {
        self.get.get(system.name())
    }

    pub fn downloads(&self) -> &BTreeMap<String, Download> {
        &self.get
    }

    pub fn at(self, version: String, get: BTreeMap<String, Download>) -> Self {
        Self {
            version,
            get,
            ..self
        }
    }

    pub fn env(&self, with: &FilledIn) -> BTreeMap<String, String> {
        with.fills_in(&self.env)
    }

    pub fn files(&self, with: &FilledIn) -> BTreeMap<String, String> {
        with.fills_in(&self.files)
    }

    pub fn takes_a_socket(&self) -> bool {
        let mut all = self.env.values().chain(self.files.values());
        all.any(|text| text.contains(SOCKET))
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

impl FilledIn<'_> {
    fn fills_in(&self, all: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let filled = all.iter().map(|(name, text)| {
            let text = text.replace(DOOR, self.door).replace(SOCKET, self.socket);
            let text = text.replace(KEY, self.key).replace(FILES, self.files);
            (name.clone(), text)
        });
        filled.collect()
    }
}

fn is_all_filled_in(text: &str) -> Result<(), String> {
    let known = [DOOR, SOCKET, KEY, FILES];
    let left = known
        .iter()
        .fold(text.to_owned(), |rest, it| rest.replace(it, ""));
    match left.contains("${") {
        true => Err(format!(
            "commands: meh fills in only {DOOR}, {SOCKET}, {KEY} and {FILES}"
        )),
        false => Ok(()),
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

fn is_a_file(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    let is_a_place = name.bytes().all(|byte| byte == b'.');
    (1..=LONGEST_FILE).contains(&name.len()) && name.bytes().all(is_fine) && !is_a_place
}

pub(super) fn is_a_path(path: &str) -> bool {
    path.len() <= LONGEST_FILE && path.split('/').all(is_a_file)
}

fn is_variable(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let is_mehs = name.starts_with(MEHS_OWN) || name.eq_ignore_ascii_case(PAST_THE_DOOR);
    !is_mehs && name.starts_with(|c: char| !c.is_ascii_digit()) && name.bytes().all(is_fine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{Kept, Package, SERVERS};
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

    const FILLED_IN: FilledIn = FilledIn {
        door: "http://meh:k@127.0.0.1:1",
        socket: "/s",
        key: "k",
        files: "/f",
    };

    #[test]
    fn it_says_where_it_is_and_what_its_started_with() {
        let it: Command = serde_json::from_value(said()).unwrap();
        assert_eq!(it.version(), "4.8.0");
        let url = &it.download(System::LinuxX64).unwrap().url;
        assert_eq!(url, "https://acme.dev/acme%404.8.0");
        assert!(it.download(System::DarwinX64).is_none());
        assert!(!it.takes_a_socket());
        let env = it.env(&FILLED_IN);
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
    fn it_brings_files_that_are_filled_in_too() {
        let config = json!({"config.yml": "at: ${SOCKET}\n", "acme/git.ini": "\tproxy = ${DOOR}"});
        let it = with("files", config).unwrap();
        assert!(it.takes_a_socket());
        let files = it.files(&FILLED_IN);
        assert_eq!(files["config.yml"], "at: /s\n");
        assert_eq!(files["acme/git.ini"], "\tproxy = http://meh:k@127.0.0.1:1");
        let before: Command = serde_json::from_value(said()).unwrap();
        assert_ne!(before.mark(), it.mark());
        assert_eq!(
            before.mark(),
            "006214665dee9dc9",
            "an older device has the same"
        );
    }

    #[test]
    fn it_can_be_one_file_of_an_archive() {
        let sum = "0a".repeat(32);
        let at = |url: &str, file: Option<&str>| {
            let mut its = json!({"url": url, "sha256": sum});
            if let Some(file) = file {
                its["file"] = json!(file);
            }
            with("get", json!({"linux-x64": its}))
        };
        let deep = "acme_1/bin/acme";
        for (name, file, packed) in [
            ("a.tar.gz", Some(deep), Some(Packed::TarGz(deep))),
            ("a.tgz", Some("acme"), Some(Packed::TarGz("acme"))),
            ("a.zip", Some("acme"), Some(Packed::Zip("acme"))),
            ("a.gz", None, Some(Packed::Gz)),
            ("a", None, None),
        ] {
            let it = at(&format!("https://acme.dev/{name}"), file).unwrap();
            assert_eq!(it.download(System::LinuxX64).unwrap().packed(), packed);
        }
        let tar = "https://acme.dev/a.tar.gz";
        for (url, file, why) in [
            (tar, None, "says which one"),
            ("https://acme.dev/a", Some("acme"), "only for a .tar.gz"),
            ("https://acme.dev/a.gz", Some("acme"), "only for a .tar.gz"),
            (tar, Some("../acme"), "isn't a path"),
            (tar, Some("/bin/acme"), "isn't a path"),
            (tar, Some("bin//acme"), "isn't a path"),
            (tar, Some(""), "isn't a path"),
        ] {
            let refused = at(url, file).unwrap_err();
            assert!(refused.contains(why), "{url} {file:?}: {refused}");
        }
    }

    #[test]
    fn what_this_meh_cant_do_is_refused() {
        let get = |system: &str, url: &str, sum: &str| json!({system: {"url": url, "sha256": sum}});
        let (at, sum) = ("https://acme.dev/a", &*"0a".repeat(32));
        let mut signed = get("linux-x64", at, sum);
        signed["linux-x64"]["signature"] = json!("abc");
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
            ("get", signed, "unknown field `signature`"),
            ("args", json!(["b"]), "unknown field `args`"),
            ("files", json!({"../a": "b"}), "isn't a path"),
            ("files", json!({"a/../../b": "b"}), "isn't a path"),
            ("files", json!({"a/./b": "b"}), "isn't a path"),
            ("files", json!({"/etc/a": "b"}), "isn't a path"),
            ("files", json!({"a/": "b"}), "isn't a path"),
            ("files", json!({"a\\b": "b"}), "isn't a path"),
            ("files", json!({"..": "b"}), "isn't a path"),
            ("files", json!({"": "b"}), "isn't a path"),
            (
                "files",
                json!({"a": "b", "a-b": "c", "a/b": "d"}),
                "a can't be a folder too",
            ),
            ("files", json!({"a": "b\u{0000}"}), "isn't text"),
            ("files", json!({"a": "${HOME}"}), "fills in only"),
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

    fn with_a_command(service: &str) -> Value {
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer", "mcp.acme.dev": "Bearer"}});
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        let env = json!({"http_proxy": "${DOOR}"});
        json!({"api": 3, "name": "Acme", "account": account,
            "commands": {service: {"version": "1.2.3", "get": get, "env": env}}})
    }

    #[test]
    fn a_command_needs_an_account_and_a_newer_meh() {
        let known = |its: &Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            Package::new(manifest, "").is_all_known()
        };
        let its = with_a_command("acme");
        assert_eq!(known(&its), Ok(()), "its account needs no server");
        for (field, value, why) in [
            ("api", json!(2), r#""api": 3"#),
            ("account", Value::Null, "need an account"),
        ] {
            let mut its = its.clone();
            its[field] = value;
            let said = known(&its).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        let odd = known(&with_a_command("a/b")).unwrap_err();
        assert!(odd.contains("lowercase"), "{odd}");
    }

    #[test]
    fn an_older_meh_gets_one_without_its_command_and_keeps_the_rest() {
        let its = with_a_command("acme");
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        let mut package = Package::new(manifest, "");
        let server = json!({"type": "http", "url": "https://mcp.acme.dev/mcp"});
        let servers = json!({"mcpServers": {"acme": server}}).to_string();
        package.files.insert(SERVERS.to_owned(), servers.into());
        let mut kept = Kept::without_files(&package).with_files_of(&package);
        kept.installation = Some("one".to_owned());
        assert_eq!(kept.commands().keys().collect::<Vec<_>>(), ["acme"]);
        let older = kept.as_known_to(2).unwrap();
        assert!(older.is_known_to(2) && older.commands().is_empty());
        assert_eq!(
            (&older.installation, &older.service, older.account()),
            (&kept.installation, &kept.service, kept.account())
        );
        assert_eq!(older.mark, older.package().unwrap().mark());
        assert_eq!(kept.as_known_to(1), None, "it has an account");
        assert_eq!(kept.as_known_to(3).unwrap().commands(), kept.commands());

        let only_a_command = Package::new(package.manifest.clone(), "");
        let kept = Kept::without_files(&only_a_command).with_files_of(&only_a_command);
        assert_eq!(kept.as_known_to(2), None, "nothing is left of it");
    }
}
