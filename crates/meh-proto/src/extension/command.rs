use super::{
    account::host_of,
    is_name,
    npm::{AtNpm, Inside},
    program::is_exact_version,
};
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
    #[serde(flatten)]
    comes: Comes,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
    env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum Comes {
    FromNpm {
        #[serde(flatten)]
        npm: AtNpm,
        since: String,
    },
    Downloaded {
        version: String,
        get: BTreeMap<String, Download>,
    },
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
    #[serde(default)]
    npm: Option<String>,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    file: Option<Inside>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    get: Option<BTreeMap<String, Download>>,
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
            npm,
            since,
            file,
            version,
            get,
            files,
            env,
        } = said;
        let refused = |why: String| Err(format!("commands: {why}"));
        let comes = match (npm, since, file, version, get) {
            (Some(npm), Some(since), file, None, None) => Comes::from_npm(npm, file, since),
            (None, None, None, Some(version), Some(get)) => Comes::downloaded(version, get),
            _ => Err("each needs either npm and since, or version and get".to_owned()),
        };
        let comes = comes.map_err(|why| format!("commands: {why}"))?;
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
        Ok(Self { comes, files, env })
    }
}

impl Comes {
    fn from_npm(npm: String, file: Option<Inside>, since: String) -> Result<Self, String> {
        let npm = AtNpm::new(npm, file);
        npm.is_whole(&since)?;
        Ok(Self::FromNpm { npm, since })
    }

    fn downloaded(version: String, get: BTreeMap<String, Download>) -> Result<Self, String> {
        if !is_exact_version(&version) {
            return Err("version needs an exact one, such as 1.2.3".to_owned());
        }
        are_downloads(&get)?;
        Ok(Self::Downloaded { version, get })
    }
}

impl Command {
    pub fn version(&self) -> &str {
        match &self.comes {
            Comes::FromNpm { since, .. } => since,
            Comes::Downloaded { version, .. } => version,
        }
    }

    pub fn npm(&self) -> Option<&AtNpm> {
        match &self.comes {
            Comes::FromNpm { npm, .. } => Some(npm),
            Comes::Downloaded { .. } => None,
        }
    }

    pub fn downloads(&self) -> Option<&BTreeMap<String, Download>> {
        match &self.comes {
            Comes::FromNpm { .. } => None,
            Comes::Downloaded { get, .. } => Some(get),
        }
    }

    pub fn at(self, version: String, get: BTreeMap<String, Download>) -> Self {
        let comes = match self.comes {
            Comes::FromNpm { npm, .. } => Comes::FromNpm {
                npm,
                since: version,
            },
            Comes::Downloaded { .. } => Comes::Downloaded { version, get },
        };
        Self { comes, ..self }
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
    use crate::extension::{API, Kept, Package};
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

    fn linux(it: &Command) -> &Download {
        &it.downloads().unwrap()["linux-x64"]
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
        assert_eq!(linux(&it).url, "https://acme.dev/acme%404.8.0");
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
    fn it_comes_from_npm_or_from_an_address_and_never_from_both() {
        let read = |its: Value| {
            let it = serde_json::from_value::<Command>(its);
            it.map_err(|error| error.to_string())
        };
        for its in [
            json!({"npm": "acme", "since": "4.9.0", "env": {"A": "${KEY}"}}),
            json!({"npm": "@acme/cli-${SYSTEM}", "file": "bin/acme", "since": "4.9.0", "env": {}}),
        ] {
            let it = read(its.clone()).unwrap();
            assert_eq!(serde_json::to_value(&it).unwrap(), its);
            assert_eq!((it.version(), it.downloads()), ("4.9.0", None));
            let newer = it.clone().at("4.10.0".to_owned(), BTreeMap::new());
            assert_eq!((newer.version(), newer.npm()), ("4.10.0", it.npm()));
        }
        let get = said()["get"].clone();
        for (its, why) in [
            (json!({}), "either npm and since"),
            (json!({"npm": "acme"}), "either npm and since"),
            (json!({"npm": "acme", "version": "4.9.0"}), "either npm"),
            (json!({"since": "4.9.0", "get": get}), "either npm"),
            (
                json!({"npm": "acme", "since": "4.9.0", "get": get}),
                "either npm",
            ),
            (
                json!({"version": "4.9.0", "get": get, "file": "a"}),
                "either npm",
            ),
            (json!({"npm": "acme", "since": "latest"}), "exact"),
            (json!({"npm": "acme@4", "since": "4.9.0"}), "name of a"),
            (
                json!({"npm": "acme", "since": "4.9.0", "file": "a"}),
                "only for a package",
            ),
        ] {
            let refused = read(its.clone()).unwrap_err();
            assert!(refused.contains(why), "{its}: {refused}");
        }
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
            assert_eq!(linux(&it).packed(), packed);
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

    #[test]
    fn each_command_of_an_account_has_a_name() {
        let known = |name: &str| {
            let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
                "client": "1", "hosts": {"acme.dev": "Bearer"}, "commands": {name: said()}});
            let its = json!({"api": API, "name": "Acme", "account": account});
            let its = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
            let named: Vec<_> = Kept::without_files(&its).commands().into_keys().collect();
            its.can_be_yours().map(|()| named)
        };
        assert_eq!(known("acme").unwrap(), ["acme"], "it needs no server");
        let odd = known("a/b").unwrap_err();
        assert!(odd.contains("lowercase"), "{odd}");
    }
}
