use super::permissions::change_called;
use crate::{
    GatewayError, Result, View,
    components::{connectors, extensions, skills},
    shared::{account::refused, permissions::AskedBy},
};
use meh_link::placement::NOT_IN_A_PROJECT;
use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};

struct Area {
    name: &'static str,
    has_name: fn(&str) -> bool,
    changes: &'static [&'static str],
    lists: fn(&View, AskedBy) -> Vec<Value>,
}

const AREAS: &[Area] = &[
    Area {
        name: "extensions",
        has_name: |_| false,
        changes: &["extension_install"],
        lists: extensions::listed_for_agents,
    },
    Area {
        name: "connectors",
        has_name: connectors::names_a_known_one,
        changes: &["connector_add"],
        lists: connectors::listed_for_agents,
    },
    Area {
        name: "skills",
        has_name: |_| false,
        changes: &["skills_add"],
        lists: skills::listed_for_agents,
    },
];

const CALL_AGAIN: &str = "Call settings_read again with about set to exactly one of these areas";
const THE_REST: &str = "Everything else in meh is the person's to change, under Settings";

impl Area {
    fn changes(&self) -> Vec<Value> {
        let all = self.changes.iter().filter_map(|name| change_called(name));
        let changes = all.map(|its| {
            let with = its.values.iter();
            let with: Map<_, _> = with
                .map(|(name, about)| ((*name).to_owned(), json!(about)))
                .collect();
            json!({"change": its.name, "about": its.about, "with": with})
        });
        changes.collect()
    }

    fn describe(&self, view: &View, by: AskedBy) -> Value {
        json!({self.name: (self.lists)(view, by), "changes": self.changes()})
    }

    fn is_named_in(&self, about: &str) -> bool {
        let without_repositories = about.split_whitespace().filter(|its| !its.contains('/'));
        let mut words =
            without_repositories.flat_map(|its| its.split(|its: char| !its.is_alphanumeric()));
        words.any(|word| {
            let word = word.to_lowercase();
            word == self.name || Some(&*word) == self.name.strip_suffix('s')
        })
    }
}

fn overview() -> Value {
    let areas = AREAS.iter().map(|its| {
        let changes = its.changes();
        json!({"about": its.name, "changes": changes})
    });
    let areas: Vec<_> = areas.collect();
    json!({"areas": areas, "next": CALL_AGAIN, "rest": THE_REST})
}

pub fn read(view: &View, thread: ThreadId, about: &str) -> Result<String> {
    let listed = view.index().threads.get(&thread);
    let target = listed.ok_or(GatewayError::NoThread)?.target;
    if target.space().is_some() {
        return Err(refused(NOT_IN_A_PROJECT));
    }
    let named: Vec<_> = AREAS.iter().filter(|its| its.is_named_in(about)).collect();
    let has_name = || AREAS.iter().find(|its| (its.has_name)(about));
    let area = match named[..] {
        [area] => Some(area),
        [] => has_name(),
        _ => None,
    };
    let its = match area {
        Some(area) => area.describe(view, AskedBy { thread, target }),
        None => overview(),
    };
    Ok(its.to_string())
}

#[cfg(test)]
mod tests;
