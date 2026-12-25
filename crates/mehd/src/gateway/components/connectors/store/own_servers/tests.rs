use super::*;
use crate::{
    gateway::{
        base::secrets,
        components::connectors::SERVICES,
        shared::settings::{self, Settings},
    },
    mcp_servers::{server_names::assign_name, servers_for_project},
    secrets::connector_secret,
    store::connector_names::Names,
};
use meh_link::shared::{McpServer, Project, State};
use meh_proto::id::ProjectId;
use rusqlite::Connection;
use std::collections::BTreeMap;

type Served = BTreeMap<String, String>;

struct Old {
    db: Connection,
}

fn id(at: u64) -> String {
    format!("{at:026}")
}

fn project(at: u64) -> ProjectId {
    id(at).parse().unwrap()
}

fn at(url: &str) -> Value {
    json!({"type": "http", "url": url, "secrets": {"Authorization": "KEY"}})
}

fn url(server: &McpServer) -> String {
    let McpServer::Http { url, .. } = server else {
        panic!("{server:?} has no address");
    };
    url.clone()
}

impl Old {
    fn new() -> Self {
        let db = Connection::open_in_memory().unwrap();
        let threads = "CREATE TABLE threads (id TEXT PRIMARY KEY, listed TEXT NOT NULL)";
        for tables in [threads, settings::TABLES, secrets::TABLES, SERVICES] {
            db.execute_batch(tables).unwrap();
        }
        Self { db }
    }

    fn has(&self, kind: &str, id: &str, json: &Value) {
        let put = "INSERT INTO settings VALUES (?1, ?2, ?3)";
        self.db.execute(put, [kind, id, &json.to_string()]).unwrap();
    }

    fn has_connector(&self, at: u64, name: &str, group: Option<&str>) {
        let server = self::at(&format!("https://{at}.dev"));
        let its = json!({"name": name, "server": server, "group": group});
        self.has("connector", &id(at), &its);
    }

    fn has_project(&self, at: u64, group: Option<&str>, own: &[&str]) {
        let one = |name: &&str| {
            let url = format!("https://{name}.project-{at}.dev");
            ((*name).to_owned(), self::at(&url))
        };
        let servers: Map<_, _> = own.iter().map(one).collect();
        let its = Project {
            name: format!("p{at}"),
            group: group.map(str::to_owned),
            ..Project::default()
        };
        let mut its = serde_json::to_value(its).unwrap();
        its["servers"] = servers.into();
        self.has("project", &id(at), &its);
    }

    fn holds(&self, name: &str) -> Option<(String, i64, String)> {
        let its = "SELECT value, since_ms, given FROM secrets WHERE name = ?1";
        self.db.query_row(its, [name], |row| row.try_into()).ok()
    }

    fn is_updated(&self) -> State {
        let tx = self.db.unchecked_transaction().unwrap();
        own_servers_are_connectors_for_one_project(&tx).unwrap();
        tx.commit().unwrap();
        let settings = Settings::load(&self.db, meh_telemetry::Uuid::nil()).unwrap();
        settings.state().clone()
    }
}

fn served(state: &State, project: ProjectId) -> Served {
    let all = servers_for_project(state, project, vec![], None).into_iter();
    let all = all.map(|its| (as_agents_know(&its.name), url(&its.server)));
    all.collect()
}

fn served_before(shared: &[(&str, bool)], is_in_work: bool, at: u64, own: &[&str]) -> Served {
    let mut taken = BTreeSet::new();
    let shared = shared.iter().zip(1..);
    let shared = shared.filter(|((_, only_work), _)| is_in_work || !only_work);
    let shared = shared.map(|((name, _), at)| (*name, format!("https://{at}.dev")));
    let own = own.iter();
    let own = own.map(|name| (*name, format!("https://{name}.project-{at}.dev")));
    let all = shared.chain(own).filter(|(name, _)| taken.insert(*name));
    let mut began_with = Names::new();
    let all = all.map(|(name, url)| (assign_name(name, &url, &mut began_with), url));
    all.collect()
}

#[test]
fn a_projects_own_server_is_a_connector_only_for_it_with_its_keys() {
    let old = Old::new();
    old.has_connector(1, "Sentry", None);
    old.has_connector(2, "Notes", Some("Work"));
    old.has_connector(3, "Docs-2", None);
    old.has_connector(4, "docs", None);
    old.has_project(1, Some("Work"), &["docs", "sentry", "notes"]);
    old.has_project(2, None, &["notes"]);
    let odd = json!({"name": 7, "servers": {"later": {"type": "later", "secrets": 1}}});
    old.has("project", &id(3), &odd);
    let unreadable = json!({"name": "it", "servers": {"docs": at("https://docs.dev")}});
    old.has("project", "4", &unreadable);
    let keys = [
        format!("project/{}/KEY", id(1)),
        format!("project/{}/UNUSED", id(1)),
        format!("project/{}/KEY", id(4)),
        connector_secret(id(1).parse().unwrap(), "KEY"),
    ];
    for name in &keys {
        let put = "INSERT INTO secrets VALUES (?1, 'hush-' || ?1, 5, 'you')";
        old.db.execute(put, [name]).unwrap();
    }
    let state = old.is_updated();
    let was = |name: &str| Some((format!("hush-{name}"), 5, "you".to_owned()));
    let own: BTreeMap<_, _> = state.connectors.iter().collect();
    let own = own
        .into_iter()
        .filter(|(_, it)| it.used_in.only_for() == Some(project(1)));
    let mut names = vec![];
    for (id, its) in own {
        assert_eq!(old.holds(&connector_secret(*id, "KEY")), was(&keys[0]));
        names.push((its.name.clone(), url(&its.server)));
    }
    names.sort();
    let expected = [
        ("docs-3", "docs"),
        ("notes-2", "notes"),
        ("sentry-2", "sentry"),
    ];
    let expected = expected.map(|(name, was)| {
        let url = format!("https://{was}.project-1.dev");
        (name.to_owned(), url)
    });
    assert_eq!(names, expected);
    let of_the_other = served(&state, project(2));
    assert_eq!(of_the_other["notes"], "https://notes.project-2.dev");
    assert_eq!(
        [&keys[0], &keys[1]].map(|name| old.holds(name)),
        [None, None]
    );
    assert_eq!(
        old.holds(&keys[2]),
        was(&keys[2]),
        "nobody could read what it's for"
    );
    assert_eq!(old.holds(&keys[3]), was(&keys[3]));
    let left: String = old
        .db
        .query_row(
            "SELECT json FROM settings WHERE id = ?1 AND kind = 'project'",
            [id(1)],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!left.contains("servers"));
    let later =
        "SELECT count(*) FROM settings WHERE json LIKE '%\"later\"%' AND kind = 'connector'";
    let later: i64 = old.db.query_row(later, [], |row| row.get(0)).unwrap();
    assert_eq!(later, 1, "it's there for a newer one");
}

#[test]
fn no_agent_gets_another_account_under_a_name_it_knew() {
    let shared = ["Sentry", "sentry", "sentry-2"].into_iter();
    let shared = shared.flat_map(|name| [(name, true), (name, false)]);
    let shared: Vec<_> = shared.collect();
    let owns: [&[&str]; 4] = [
        &[],
        &["sentry"],
        &["Sentry", "sentry"],
        &["Sentry-2", "sentry", "sentry-2", "sentry-2-2"],
    ];
    for one in &shared {
        for two in &shared {
            for three in &shared {
                for own in owns {
                    let all = [*one, *two, *three];
                    let old = Old::new();
                    for ((name, only_work), at) in all.iter().zip(1..) {
                        old.has_connector(at, name, only_work.then_some("Work"));
                    }
                    old.has_project(1, Some("Work"), own);
                    old.has_project(2, None, own);
                    let state = old.is_updated();
                    for (at, is_in_work) in [(1, true), (2, false)] {
                        let before = served_before(&all, is_in_work, at, own);
                        let now = served(&state, project(at));
                        let what = format!("{all:?} and {own:?}: {before:?}, {now:?}");
                        for (name, url) in &before {
                            assert!(now.get(name).is_none_or(|its| its == url), "{what}");
                            assert!(now.values().any(|its| its == url), "{what}");
                        }
                    }
                    let mut names = BTreeSet::new();
                    let all = state.connectors.values();
                    let mut all =
                        all.map(|it| (as_agents_know(&it.name), format!("{:?}", it.used_in)));
                    assert!(all.all(|it| names.insert(it)), "{:?}", state.connectors);
                }
            }
        }
    }
}

#[test]
fn one_that_agents_knew_by_a_number_keeps_it() {
    let old = Old::new();
    old.has_connector(1, "Sentry", None);
    old.has_project(1, None, &["sentry", "sentry-2"]);
    let now = served(&old.is_updated(), project(1));
    assert_eq!(now["sentry"], "https://1.dev");
    assert_eq!(now["sentry-2"], "https://sentry.project-1.dev");
    assert_eq!(now["sentry-2-2"], "https://sentry-2.project-1.dev");
}

#[test]
fn updating_again_comes_to_the_same() {
    let old = Old::new();
    old.has_connector(1, "sentry", None);
    old.has_project(1, None, &["sentry"]);
    let again = Old::new();
    again.has_connector(1, "sentry", None);
    again.has_project(1, None, &["sentry"]);
    let once = old.is_updated();
    assert_eq!(old.is_updated(), once);
    assert_eq!(
        again.is_updated(),
        once,
        "after it went back to the last version"
    );
    let own = once
        .connectors
        .values()
        .find(|it| it.used_in.only_for().is_some());
    assert_eq!(own.unwrap().name, "sentry-2");
}
