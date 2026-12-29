use super::State;
use crate::release::Version;
use meh_proto::extension::{Command, Download};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandUpdate {
    pub version: String,
    pub get: BTreeMap<String, Download>,
}

pub type CommandUpdates = BTreeMap<String, CommandUpdate>;

pub fn kept_for(name: &str, command: &Command) -> Option<String> {
    let at = command.is_followed_at()?;
    Some(format!("{name} {at}"))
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
    pub fn newest_of(&self, name: &str, command: Command) -> Command {
        let kept = kept_for(name, &command);
        let found = kept.and_then(|kept| self.newer_commands.get(&kept));
        let shipped = command.version();
        let found =
            found.filter(|its| its.version == shipped || is_newer_than(&its.version, shipped));
        match found.cloned() {
            Some(CommandUpdate { version, get }) => command.at(version, get),
            None => command,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn at(version: &str) -> Value {
        let url = format!("https://github.com/acme/cli/releases/download/v{version}/acme");
        json!({"linux-x64": {"url": url, "sha256": "0a".repeat(32)}})
    }

    fn read(command: Value) -> Command {
        serde_json::from_value(command).unwrap()
    }

    #[test]
    fn one_from_github_is_the_newest_that_was_found_and_the_first_needs_finding_too() {
        let ships = json!({"github": "acme/cli", "since": "2.8.0",
            "file": {"linux-x64": "acme"}, "env": {"A": "${KEY}"}});
        let ships = read(ships);
        for (version, is_taken) in [
            ("2.8.0", true),
            ("2.9.0", true),
            ("2.10.1", true),
            ("2.7.9", false),
            ("3.0.0", false),
            ("2.9.0-dev.4", false),
            ("newest", false),
        ] {
            let found = json!({"version": version, "get": at(version)});
            let found = serde_json::from_value(found).unwrap();
            let state = State {
                newer_commands: [(kept_for("acme", &ships).unwrap(), found)].into(),
                ..State::default()
            };
            let its = state.newest_of("acme", ships.clone());
            let as_found = json!({"version": version, "get": at(version), "env": {"A": "${KEY}"}});
            match is_taken {
                true => assert_eq!(its, read(as_found), "all else stays"),
                false => assert_eq!(its, ships, "{version}"),
            }
        }
    }

    #[test]
    fn one_at_an_address_is_only_ever_what_its_author_says() {
        let its = read(json!({"version": "2.8.0", "get": at("2.8.0")}));
        assert_eq!(kept_for("acme", &its), None);
        let from_before = json!({"version": "2.9.0", "get": at("2.9.0")});
        let state = State {
            newer_commands: [(
                "acme".to_owned(),
                serde_json::from_value(from_before).unwrap(),
            )]
            .into(),
            ..State::default()
        };
        assert_eq!(state.newest_of("acme", its.clone()), its);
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
                (kept_for("acme", &its).unwrap(), at_npm),
                ("acme".to_owned(), downloaded),
            ]
            .into(),
            ..State::default()
        };
        let runs = |command: &Command| state.newest_of("acme", command.clone());
        assert_eq!(runs(&its).version(), "2.9.0");
        assert_eq!(runs(&another), another);
        assert!(
            state
                .newer_commands
                .keys()
                .all(|its| is_kept_for(its, "acme"))
        );
    }
}
