use super::permissions::{change_called, vocabulary};
use crate::{
    GatewayError, Result, View,
    components::{connectors, extensions, skills},
    shared::{account::refused, permissions::AskedBy},
};
use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};

struct Area {
    name: &'static str,
    has_name: fn(&str) -> bool,
    may_access: fn(&View, ThreadId) -> Result<()>,
    changes: &'static [&'static str],
    lists: fn(&View, AskedBy) -> Vec<Value>,
    extra: Option<fn() -> (&'static str, Value)>,
}

const AREAS: &[Area] = &[
    Area {
        name: "extensions",
        has_name: |_| false,
        may_access: |_, _| Ok(()),
        changes: &["extension_install"],
        lists: extensions::listed_for_agents,
        extra: None,
    },
    Area {
        name: "connectors",
        has_name: connectors::names_a_known_one,
        may_access: |_, _| Ok(()),
        changes: &["connector_add"],
        lists: connectors::listed_for_agents,
        extra: None,
    },
    Area {
        name: "skills",
        has_name: |_| false,
        may_access: |_, _| Ok(()),
        changes: &["skills_add"],
        lists: skills::listed_for_agents,
        extra: None,
    },
    Area {
        name: "words",
        has_name: vocabulary::names_vocabulary,
        may_access: vocabulary::may_access,
        changes: &["words_set"],
        lists: vocabulary::listed_for_agents,
        extra: Some(|| ("limits", vocabulary::limits())),
    },
];

const CALL_AGAIN: &str = "Call settings_read again with about set to exactly one of these areas";
const THE_REST: &str = "Everything else in meh is the person's to change, under Settings";
const NOT_FROM_A_SPACE: &str = "A space can't change these. The person can, in Settings, or ask for it in a thread of the project itself";
const SPACE_DELETING: &str = "that space is being deleted";

impl Area {
    fn changes(&self, is_space: bool) -> Vec<Value> {
        let all = self.changes.iter().filter_map(|name| change_called(name));
        let all = all.filter(|its| !is_space || its.allows_spaces());
        let changes = all.map(|its| {
            let with = its.values.iter();
            let with: Map<_, _> = with
                .map(|(name, about)| ((*name).to_owned(), json!(about)))
                .collect();
            json!({"change": its.name, "about": its.about, "with": with})
        });
        changes.collect()
    }

    fn add_changes(&self, out: &mut Value, is_space: bool) {
        let changes = self.changes(is_space);
        if changes.len() < self.changes.len() {
            out["note"] = NOT_FROM_A_SPACE.into();
        }
        out["changes"] = changes.into();
    }

    fn describe(&self, view: &View, by: AskedBy) -> Value {
        let mut out = json!({self.name: (self.lists)(view, by)});
        self.add_changes(&mut out, by.target.space().is_some());
        if let Some(extra) = self.extra {
            let (key, value) = extra();
            out[key] = value;
        }
        out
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

fn overview(view: &View, thread: ThreadId, is_space: bool) -> Value {
    let areas = AREAS
        .iter()
        .filter(|its| (its.may_access)(view, thread).is_ok())
        .map(|its| {
            let mut area = json!({"about": its.name});
            its.add_changes(&mut area, is_space);
            area
        });
    let areas: Vec<_> = areas.collect();
    json!({"areas": areas, "next": CALL_AGAIN, "rest": THE_REST})
}

pub fn read(view: &View, thread: ThreadId, about: &str) -> Result<String> {
    let listed = view.index().threads.get(&thread);
    let target = listed.ok_or(GatewayError::NoThread)?.target;
    let is_space = target.space().is_some();
    if let Some(space_id) = target.space()
        && view
            .index()
            .spaces
            .get(&space_id)
            .is_some_and(|its| its.deleting)
    {
        return Err(refused(SPACE_DELETING));
    }
    let named: Vec<_> = AREAS.iter().filter(|its| its.is_named_in(about)).collect();
    let has_name = || AREAS.iter().find(|its| (its.has_name)(about));
    let area = match named[..] {
        [area] => Some(area),
        [] => has_name(),
        _ => None,
    };
    let its = match area {
        Some(area) => {
            (area.may_access)(view, thread)?;
            area.describe(view, AskedBy { thread, target })
        }
        None => overview(view, thread, is_space),
    };
    Ok(its.to_string())
}

#[cfg(test)]
mod tests;
