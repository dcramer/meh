use super::*;
use crate::store::Change;
use crate::{
    habitat::Worktree,
    migrate::migrate,
    store::{STEPS, Store},
};
use meh_proto::{
    event::{EventKind, ModelChoice},
    id::{ProfileId, ProjectId},
};
use std::collections::BTreeSet;

const WHOLE: usize = 14;

fn add(store: &mut Store, n: u64, port: Option<u16>) -> (ThreadId, Option<u16>) {
    let thread = ThreadId::made_at(n);
    let created = EventKind::Created {
        title: "One".into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        parent: None,
        is_sandboxed: false,
    };
    let local = Local {
        worktree: Worktree::default(),
        port,
        ..Local::default()
    };
    let project = ProjectId::made_at(1);
    store
        .create(thread, project, 1, vec![created], &local)
        .unwrap();
    (thread, store.local(thread).unwrap().port)
}

fn save(store: &mut Store, thread: ThreadId, change: impl FnOnce(&mut Local)) -> Option<u16> {
    let mut local = store.local(thread).unwrap();
    change(&mut local);
    let change = Change {
        local: Some(local),
        ..Change::default()
    };
    let saved = store.commit(thread, 2, &change).unwrap().local.unwrap();
    assert_eq!(store.local(thread).unwrap(), saved);
    saved.port
}

#[test]
fn a_thread_has_a_port_of_its_own_while_its_worktree_is_there() {
    let mut store = Store::in_memory().unwrap();
    let (one, its) = add(&mut store, 1, None);
    let (_, other) = add(&mut store, 2, its);
    assert!(its.is_some() && other.is_some());
    assert_ne!(its, other);

    assert_eq!(save(&mut store, one, |local| local.wakes = 1), its);
    assert_eq!(save(&mut store, one, |local| local.port = other), its);
    assert_eq!(save(&mut store, one, |local| local.removed = true), None);
    let again = save(&mut store, one, |local| local.removed = false);
    assert!(again.is_some() && again != other);
}

#[test]
fn a_port_is_free_when_no_thread_has_it_and_nobody_listens_on_it() {
    let mut store = Store::in_memory().unwrap();
    let (_, its) = add(&mut store, 1, None);
    let its = its.unwrap();
    let near = its..its + 3;
    let found = |is_quiet: fn(u16, u16) -> bool| {
        let taken = taken(&store.db).unwrap();
        let found = (0..50).map(|_| free(&taken, near.clone(), |port| is_quiet(port, its)));
        found.collect::<BTreeSet<_>>()
    };
    assert_eq!(found(|_, _| true), [Some(its + 1), Some(its + 2)].into());
    assert_eq!(found(|port, its| port != its + 1), [Some(its + 2)].into());
    assert_eq!(found(|_, _| false), [None].into());
}

const OLD: [(&str, &str, &str); 9] = [
    ("1", "{}", r#"{"repo":"/r","port":20001}"#),
    ("2", r#"{"archived":"by_hand"}"#, r#"{"port":20002}"#),
    ("3", r#"{"archived":null}"#, r#"{"port":20002,"wakes":3}"#),
    ("4", "{}", r#"{"port":20002}"#),
    (
        "5",
        r#"{"archived":"merged"}"#,
        r#"{"port":20003,"removed":true}"#,
    ),
    (
        "6",
        r#"{"archived":"by_hand"}"#,
        r#"{"port":20003,"removed":false}"#,
    ),
    ("7", "{}", r#"{"port":null}"#),
    ("8", "not JSON", "not JSON"),
    ("9", "not JSON", r#"{"port":20001}"#),
];

fn from_before() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None, &STEPS[..WHOLE - 1]).unwrap();
    for (id, summary, local) in OLD {
        let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, ?3)";
        db.execute(add, [id, summary, local]).unwrap();
    }
    db
}

fn locals(db: &Connection) -> Vec<String> {
    let mut query = db.prepare("SELECT local FROM threads ORDER BY id").unwrap();
    let rows = query.query_map([], |row| row.get(0)).unwrap();
    rows.collect::<rusqlite::Result<_>>().unwrap()
}

#[test]
fn of_old_threads_that_share_a_port_the_oldest_in_use_keeps_it() {
    let mut db = from_before();
    migrate(&mut db, None, &STEPS[..WHOLE]).unwrap();
    assert_eq!(
        locals(&db),
        [
            r#"{"repo":"/r","port":20001}"#,
            "{}",
            r#"{"port":20002,"wakes":3}"#,
            "{}",
            r#"{"removed":true}"#,
            r#"{"port":20003,"removed":false}"#,
            r#"{"port":null}"#,
            "not JSON",
            "{}",
        ]
    );
    let twice = r#"UPDATE threads SET local = '{"port":20001}' WHERE id = '7'"#;
    assert!(db.execute(twice, []).is_err(), "the database refuses it");
}

#[test]
fn old_threads_that_lost_their_port_have_another_as_soon_as_its_open() {
    let mut store = Store::prepare(from_before(), None).unwrap();
    let ports = |store: &Store| {
        let all = locals(&store.db).into_iter();
        let port = |local: String| {
            let local: serde_json::Value = serde_json::from_str(&local).ok()?;
            local["port"].as_u64()
        };
        all.map(port).collect::<Vec<_>>()
    };
    let given = ports(&store);
    let has: Vec<_> = given.iter().map(Option::is_some).collect();
    let but_the_removed_and_the_broken = [true, true, true, true, false, true, true, false, true];
    assert_eq!(has, but_the_removed_and_the_broken);
    let each: BTreeSet<_> = given.iter().flatten().collect();
    assert_eq!(each.len(), 7, "{given:?}");
    give_missing(&mut store.db).unwrap();
    assert_eq!(ports(&store), given);
}
