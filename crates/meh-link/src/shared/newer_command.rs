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
        let newer = self.newer_commands.get(name);
        let newer = newer
            .filter(|its| !is_own(of.as_str()) && is_newer_than(&its.version, command.version()));
        match newer.cloned() {
            Some(NewerCommand { version, get }) => command.at(version, get),
            None => command,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::system::System;
    use serde_json::json;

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
            let url = &its.download(System::LinuxX64).unwrap().url;
            assert_eq!(*url, format!("https://acme.dev/{runs}"));
            let same = its.at("2.8.0".to_owned(), ships.downloads().clone());
            assert_eq!(same, ships, "all else stays");
        }
    }
}
