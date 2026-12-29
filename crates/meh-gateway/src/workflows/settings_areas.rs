use super::permissions::change_called;
use crate::{
    GatewayError, Result, View,
    components::{connectors, extensions, skills},
    shared::permissions::AskedBy,
};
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

fn areas() -> impl Iterator<Item = &'static Area> {
    let has_changes = |its: &&Area| its.changes.iter().any(|name| change_called(name).is_some());
    AREAS.iter().filter(has_changes)
}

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
        let mut words = about.split(|its: char| !its.is_alphanumeric());
        words.any(|word| {
            let word = word.to_lowercase();
            word == self.name || Some(&*word) == self.name.strip_suffix('s')
        })
    }
}

fn overview() -> Value {
    let areas = areas().map(|its| {
        let changes = its.changes();
        json!({"about": its.name, "changes": changes})
    });
    let areas: Vec<_> = areas.collect();
    json!({"areas": areas, "next": CALL_AGAIN, "rest": THE_REST})
}

pub fn read(view: &View, thread: ThreadId, about: &str) -> Result<String> {
    let listed = view.index().threads.get(&thread);
    let project = listed.ok_or(GatewayError::NoThread)?.project;
    let named: Vec<_> = areas().filter(|its| its.is_named_in(about)).collect();
    let has_name = || areas().find(|its| (its.has_name)(about));
    let area = match named[..] {
        [area] => Some(area),
        [] => has_name(),
        _ => None,
    };
    let its = match area {
        Some(area) => area.describe(view, AskedBy { thread, project }),
        None => overview(),
    };
    Ok(its.to_string())
}

#[cfg(test)]
mod tests;
