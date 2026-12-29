#[cfg(test)]
mod tests;

use meh_daemon_common::migrate::Failure;
use meh_link::{
    icons::sum_of,
    servers::{as_agents_know, plain_name},
};
use meh_proto::id::{ConnectorId, ProjectId};
use rusqlite::{Transaction, params};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const COPY: &str = "INSERT OR REPLACE INTO secrets (name, value, since_ms, given)
     SELECT ?1, value, since_ms, given FROM secrets WHERE name = ?2";
const PUT: &str = "INSERT OR REPLACE INTO settings (kind, id, json) VALUES (?1, ?2, ?3)";

type Row = (String, Map<String, Value>);

#[derive(Clone, PartialEq)]
enum Whose {
    Everyones,
    Groups(String),
    Projects { id: String, group: Option<String> },
}

struct One {
    id: String,
    name: String,
    whose: Whose,
    rest: Map<String, Value>,
}

impl Whose {
    fn both_reach_one(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Everyones, _) | (_, Self::Everyones) => true,
            (Self::Groups(one), Self::Groups(other)) => one == other,
            (Self::Projects { id, .. }, Self::Projects { id: other, .. }) => id == other,
            (Self::Groups(its), Self::Projects { group, .. })
            | (Self::Projects { group, .. }, Self::Groups(its)) => group.as_ref() == Some(its),
        }
    }

    fn how_narrow(&self) -> u8 {
        match self {
            Self::Everyones => 0,
            Self::Groups(_) => 1,
            Self::Projects { .. } => 2,
        }
    }
}

impl One {
    fn was_hidden_by(&self, first: &Self) -> bool {
        plain_name(&self.name) == plain_name(&first.name) && self.whose.both_reach_one(&first.whose)
    }

    fn clashes_with(&self, first: &Self, is_renamed: bool) -> bool {
        let both_had_it = !self.was_hidden_by(first);
        let is_as_narrow = self.whose.how_narrow() >= first.whose.how_narrow();
        as_agents_know(&self.name) == as_agents_know(&first.name)
            && self.whose.both_reach_one(&first.whose)
            && (is_renamed || both_had_it || is_as_narrow)
    }
}

struct Agents {
    whose: Whose,
    knew: BTreeMap<String, usize>,
}

impl Agents {
    fn of(whose: Whose, all: &[One]) -> Self {
        let (mut served, mut knew) = (BTreeSet::new(), BTreeMap::new());
        for (at, one) in all.iter().enumerate() {
            if one.whose.both_reach_one(&whose) && served.insert(plain_name(&one.name)) {
                let own = as_agents_know(&one.name);
                let others = (2..).map(|n| format!("{own}-{n}"));
                let mut names = std::iter::once(own.clone()).chain(others);
                let free = names.find(|name| !knew.contains_key(name));
                knew.extend(free.map(|name| (name, at)));
            }
        }
        Self { whose, knew }
    }

    fn knew_another(&self, name: &str, all: &[One], at: usize) -> Option<usize> {
        let reaches = all[at].whose.both_reach_one(&self.whose);
        let its = self.knew.get(name).filter(|_| reaches)?;
        (*its != at).then_some(*its)
    }
}

pub fn own_servers_are_connectors_for_one_project(tx: &Transaction) -> Result<(), Failure> {
    let mut all: Vec<_> = rows(tx, "connector")?.into_iter().map(shared).collect();
    let connectors = all.len();
    let mut projects = vec![];
    for (id, mut project) in rows(tx, "project")? {
        if id.parse::<ProjectId>().is_err() {
            continue;
        }
        let group = text(&project, "group");
        projects.push(Whose::Projects {
            id: id.clone(),
            group: group.clone(),
        });
        let Some(Value::Object(servers)) = project.remove("servers") else {
            continue;
        };
        for (name, server) in servers.into_iter().collect::<BTreeMap<_, _>>() {
            let connector = always_the_same_id(&id, &name)?;
            for secret in secrets(&server) {
                let kept = format!("connector/{connector}/{secret}");
                tx.execute(COPY, [kept, format!("project/{id}/{secret}")])?;
            }
            let rest = json!({"server": server, "group": null, "project": id});
            let (id, group) = (id.clone(), group.clone());
            all.push(One {
                id: connector,
                name,
                whose: Whose::Projects { id, group },
                rest: rest.as_object().cloned().unwrap_or_default(),
            });
        }
        let forget = "DELETE FROM secrets WHERE substr(name, 1, length(?1)) = ?1";
        tx.execute(forget, [format!("project/{id}/")])?;
        tx.execute(
            PUT,
            params!["project", id, Value::Object(project).to_string()],
        )?;
    }
    let renamed = names_of_their_own(&mut all, projects);
    for (at, one) in all.into_iter().enumerate() {
        if at >= connectors || renamed.contains(&at) {
            let mut its = one.rest;
            its.insert("name".to_owned(), one.name.into());
            tx.execute(
                PUT,
                params!["connector", one.id, Value::Object(its).to_string()],
            )?;
        }
    }
    tx.execute("DELETE FROM services WHERE key LIKE 'project/%'", [])?;
    Ok(())
}

fn always_the_same_id(project: &str, name: &str) -> Result<String, Failure> {
    let made_at = project.get(..10).unwrap_or_default();
    let rest = sum_of(format!("{project}/{name}").as_bytes());
    let id = format!("{made_at}{}", rest[..16].to_uppercase());
    Ok(id.parse::<ConnectorId>()?.to_string())
}

fn names_of_their_own(all: &mut [One], projects: Vec<Whose>) -> BTreeSet<usize> {
    let agents = projects.into_iter().map(|its| Agents::of(its, all));
    let agents: Vec<_> = agents.collect();
    let was_a_number_of_another = |at: usize| {
        let name = as_agents_know(&all[at].name);
        let another = |its: &Agents| its.knew_another(&name, all, at);
        let mut others = agents.iter().filter_map(another);
        others.any(|other| as_agents_know(&all[other].name) != name)
    };
    let mut renamed = BTreeSet::new();
    for (at, one) in all.iter().enumerate() {
        let mut before = all[..at].iter().enumerate();
        if was_a_number_of_another(at)
            || before.any(|(first, its)| one.clashes_with(its, renamed.contains(&first)))
        {
            renamed.insert(at);
        }
    }
    let was_hidden = |at: &usize| all[..*at].iter().any(|first| all[*at].was_hidden_by(first));
    let (hidden, served): (Vec<_>, Vec<_>) = renamed.iter().copied().partition(was_hidden);
    let keeps = all.iter().enumerate();
    let keeps = keeps.filter(|(at, _)| !renamed.contains(at));
    let mut taken: BTreeSet<_> = keeps.map(|(_, one)| as_agents_know(&one.name)).collect();
    for at in served.into_iter().chain(hidden) {
        let mut numbered = (2..).map(|n| format!("{}-{n}", all[at].name));
        let is_free = |name: &String| {
            let name = as_agents_know(name);
            let mut agents = agents.iter();
            let was_anothers = agents.any(|its| its.knew_another(&name, all, at).is_some());
            !was_anothers && taken.insert(name)
        };
        if let Some(name) = numbered.find(is_free) {
            all[at].name = name;
        }
    }
    renamed
}

fn rows(tx: &Transaction, kind: &str) -> Result<Vec<Row>, Failure> {
    let mut all = tx.prepare("SELECT id, json FROM settings WHERE kind = ?1 ORDER BY id")?;
    let all = all.query_map([kind], |row| <(String, String)>::try_from(row))?;
    let all = all.collect::<rusqlite::Result<Vec<_>>>()?.into_iter();
    let read = |(id, text): (String, String)| Some((id, serde_json::from_str(&text).ok()?));
    Ok(all.filter_map(read).collect())
}

fn shared((id, rest): Row) -> One {
    let whose = text(&rest, "group").map_or(Whose::Everyones, Whose::Groups);
    let name = text(&rest, "name").unwrap_or_default();
    One {
        id,
        name,
        whose,
        rest,
    }
}

fn text(its: &Map<String, Value>, field: &str) -> Option<String> {
    its.get(field)?.as_str().map(str::to_owned)
}

fn secrets(server: &Value) -> BTreeSet<String> {
    let all: Vec<_> = match server.get("secrets") {
        Some(Value::Array(names)) => names.iter().collect(),
        Some(Value::Object(headers)) => headers.values().collect(),
        _ => vec![],
    };
    let all = all.into_iter().filter_map(Value::as_str);
    all.map(str::to_owned).collect()
}
