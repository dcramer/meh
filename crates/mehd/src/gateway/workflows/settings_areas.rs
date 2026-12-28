use super::permissions::change_called;
use crate::gateway::{
    GatewayError, Result, View, components::extensions::listed_for_agents,
    shared::permissions::AskedBy,
};
use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};

struct Area {
    name: &'static str,
    changes: &'static [&'static str],
    lists: fn(&View, AskedBy) -> Vec<Value>,
}

const AREAS: &[Area] = &[Area {
    name: "extensions",
    changes: &["extension_install"],
    lists: listed_for_agents,
}];

const CALL_AGAIN: &str = "Call settings_read again with about set to exactly one of these areas";
const CONNECTORS: &str = "They're the person's to add, under Settings > Connectors. Some services, such as Sentry, are extensions";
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
        let mut words = about.split(|its: char| !its.is_alphanumeric());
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
    json!({"areas": areas, "next": CALL_AGAIN, "connectors": CONNECTORS, "rest": THE_REST})
}

pub fn read(view: &View, thread: ThreadId, about: &str) -> Result<String> {
    let listed = view.index().threads.get(&thread);
    let project = listed.ok_or(GatewayError::NoThread)?.project;
    let mut areas = AREAS.iter();
    let its = match areas.find(|its| its.is_named_in(about)) {
        Some(area) => area.describe(view, AskedBy { thread, project }),
        None => overview(),
    };
    Ok(its.to_string())
}

#[cfg(test)]
mod tests;
