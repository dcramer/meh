use super::State;
use crate::release::Version;
use meh_proto::extension::{Command, Download, ExtensionId, is_own};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewerCommand {
    pub version: String,
    pub get: BTreeMap<String, Download>,
}

pub type NewerCommands = BTreeMap<String, NewerCommand>;

pub fn kept_for(name: &str, command: &Command) -> String {
    let npm = command
        .npm()
        .and_then(|npm| serde_json::to_string(npm).ok());
    npm.map_or_else(|| name.to_owned(), |npm| format!("{name} {npm}"))
}

pub fn is_kept_for(kept: &str, name: &str) -> bool {
    kept.split(' ').next() == Some(name)
}

pub fn is_newer_than(it: &str, shipped: &str) -> bool {
    let read = |version: &str| version.parse::<Version>().ok();
    let both = read(it).zip(read(shipped));
    both.is_some_and(|(it, shipped)| {
        let is_as_big = it.four_numbers()[0] == shipped.four_numbers()[0];
        it.is_release() && is_as_big && it > shipped
    })
}

impl State {
    pub fn newest_of(&self, of: ExtensionId, name: &str, command: Command) -> Command {
        let newer = self.newer_commands.get(&kept_for(name, &command));
        let is_followed = !is_own(of.as_str()) || command.npm().is_some();
        let newer =
            newer.filter(|its| is_followed && is_newer_than(&its.version, command.version()));
        match newer.cloned() {
            Some(NewerCommand { version, get }) => command.at(version, get),
            None => command,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn at(version: &str) -> serde_json::Value {
        let url = format!("https://acme.dev/{version}");
        json!({"linux-x64": {"url": url, "sha256": "0a".repeat(32)}})
    }

    #[test]
    fn only_a_newer_one_replaces_what_ships_and_never_your_own() {
        let ships = json!({"version": "2.8.0", "get": at("2.8.0"), "env": {"A": "${KEY}"}});
        let ships: Command = serde_json::from_value(ships).unwrap();
        for (version, of, runs) in [
            ("2.9.0", "acme", "2.9.0"),
            ("2.10.1", "acme", "2.10.1"),
            ("2.8.0", "acme", "2.8.0"),
            ("2.7.9", "acme", "2.8.0"),
            ("3.0.0", "acme", "2.8.0"),
            ("2.9.0-dev.4", "acme", "2.8.0"),
            ("newest", "acme", "2.8.0"),
            ("2.9.0", "own:acme", "2.8.0"),
        ] {
            let newer = json!({"version": version, "get": at(version)});
            let newer = serde_json::from_value(newer).unwrap();
            let state = State {
                newer_commands: [("acme".to_owned(), newer)].into(),
                ..State::default()
            };
            let its = state.newest_of(of.parse().unwrap(), "acme", ships.clone());
            assert_eq!(its.version(), runs, "{version} of {of}");
            let url = &its.downloads().unwrap()["linux-x64"].url;
            assert_eq!(*url, format!("https://acme.dev/{runs}"));
            let same = its.at("2.8.0".to_owned(), ships.downloads().unwrap().clone());
            assert_eq!(same, ships, "all else stays");
        }
    }

    #[test]
    fn one_from_npm_only_takes_a_newer_one_of_its_package() {
        let from = |npm: &str| -> Command {
            serde_json::from_value(json!({"npm": npm, "since": "2.8.0"})).unwrap()
        };
        let (its, another) = (from("acme"), from("@other/acme"));
        let on = |systems: Value| -> Command {
            let its = json!({"npm": "acme-${SYSTEM}", "file": systems, "since": "2.8.0"});
            serde_json::from_value(its).unwrap()
        };
        let on_linux = kept_for("acme", &on(json!({"linux-x64": "acme"})));
        let on_a_mac_too = on(json!({"linux-x64": "acme", "darwin-x64": "acme"}));
        assert_ne!(on_linux, kept_for("acme", &on_a_mac_too));
        let at_npm = json!({"version": "2.9.0", "get": {}});
        let downloaded = json!({"version": "2.9.5", "get": at("2.9.5")});
        let [at_npm, downloaded] =
            [at_npm, downloaded].map(|it| serde_json::from_value(it).unwrap());
        let state = State {
            newer_commands: [
                (kept_for("acme", &its), at_npm),
                ("acme".to_owned(), downloaded),
            ]
            .into(),
            ..State::default()
        };
        for of in ["acme", "own:acme"] {
            let runs = |command: &Command| {
                let of = of.parse().unwrap();
                state
                    .newest_of(of, "acme", command.clone())
                    .version()
                    .to_owned()
            };
            assert_eq!(runs(&its), "2.9.0", "{of}");
            assert_eq!(runs(&another), "2.8.0", "{of}");
        }
        assert!(
            state
                .newer_commands
                .keys()
                .all(|its| is_kept_for(its, "acme"))
        );
    }
}
