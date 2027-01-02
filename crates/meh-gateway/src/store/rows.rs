mod fixture;

use super::super::{
    Elsewhere, Gateway,
    base::stored_values::{OnDecodeError, ValueKind},
    test_harness::{at_once, opened, project},
    workflows::threads::delete_thread_with_artifacts,
};
use crate::now_ms;
use What::*;
use fixture::{Those, fill, put_builds};
use meh_daemon_common::internet::Internet;
use meh_link::{
    api::{Scope, artifacts::ArtifactDisposition, threads::DeleteThreadWithArtifacts},
    keys::DeviceKey,
    shared::{
        State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::id::{DeviceId, ProjectId};
use rusqlite::{Connection, types::ValueRef};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    Device,
    Project,
    Profile,
    Connector,
    Thread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    Stays,
    Goes,
    IsMadeAnew,
}

const EVERY: [What; 5] = [Device, Project, Profile, Connector, Thread];

const GOES_WHEN_NOTHING_HAS_IT: [(&str, &str); 5] = [
    ("artifact_extension_notes", "extension_id"),
    ("connector_tools", "server"),
    ("learned", "service"),
    ("packages", "mark"),
    ("services", "key"),
];

const MADE_ANEW: [ValueKind; 3] = [
    ValueKind::Ran,
    ValueKind::ReceiptKey,
    ValueKind::SkillSource,
];

const STILL_NAMED: [(What, &str, &str); 27] = [
    (Device, "audit", "the log says who did what"),
    (Device, "gone", "its ID never comes back"),
    (Device, "kept: connector_key", "where a key came from"),
    (Device, "secrets", "who gave a key"),
    (
        Device,
        "settings",
        "when an extension went, by which device",
    ),
    (Device, "space_memory_snapshots", "whose memory it was"),
    (Device, "spaces", "it's unavailable, and what's known stays"),
    (Device, "used_from", "what was used stays counted"),
    (Project, "exporting", "a turn it still has to send"),
    (Project, "gone", "its ID never comes back"),
    (Project, "kept: starting", "it says why it can't start"),
    (Project, "threads", "its threads stay"),
    (Project, "used", "what was used stays counted"),
    (Profile, "exporting", "a turn it still has to send"),
    (Profile, "gone", "its ID never comes back"),
    (Profile, "kept: starting", "it says why it can't start"),
    (Profile, "threads", "its threads stay"),
    (Profile, "used", "what was used stays counted"),
    (
        Connector,
        "ending",
        "a sign-in it still has to end at the service",
    ),
    (
        Connector,
        "event_subscriptions",
        "who waits for its events still has to be told",
    ),
    (Connector, "gone", "its ID never comes back"),
    (
        Connector,
        "kept: webhook_address",
        "its service may still send webhooks for two hours",
    ),
    (Thread, "audit", "the log says who did what"),
    (Thread, "deletions", "its device still has to delete it"),
    (Thread, "kept: placed", "starting it again is refused"),
    (Thread, "repository_looks", "a look counts for an hour"),
    (Thread, "used", "what was used stays counted"),
];

const NOT_JSON: Odd = Odd {
    sql: "'{'",
    shows_as: "{",
    is_text: true,
};
const NOT_TEXT: Odd = Odd {
    sql: "CAST(x'7bff' AS TEXT)",
    shows_as: "{\u{fffd}",
    is_text: false,
};

type Row = BTreeMap<String, String>;
type Key = (String, Vec<String>);
type Rows = BTreeMap<Key, Row>;

#[derive(Clone, Copy)]
struct Odd {
    sql: &'static str,
    shows_as: &'static str,
    is_text: bool,
}

struct Column {
    table: String,
    name: String,
    is_text: bool,
    is_in_the_key: bool,
}

impl Column {
    fn is_the_kind_kept(&self) -> bool {
        self.table == "kept" && self.name == "kind"
    }
}

struct Database(Connection);

struct Office {
    key: DeviceKey,
    those: Vec<Those>,
    full: Vec<u8>,
}

struct Copy {
    folder: meh_testing::TestDir,
    key: DeviceKey,
}

fn shown(value: ValueRef) -> String {
    match value {
        ValueRef::Null => String::new(),
        ValueRef::Integer(it) => it.to_string(),
        ValueRef::Real(it) => it.to_string(),
        ValueRef::Text(it) | ValueRef::Blob(it) => String::from_utf8_lossy(it).into_owned(),
    }
}

fn place(table: &str, row: &Row) -> String {
    match row.get("kind").filter(|_| table == "kept") {
        Some(kind) => format!("kept: {kind}"),
        None => table.to_owned(),
    }
}

impl Database {
    fn columns(&self) -> Vec<Column> {
        let all = "SELECT its.name, of.name, of.type = 'TEXT', of.pk > 0
                   FROM sqlite_schema its, pragma_table_info(its.name) of
                   WHERE its.type = 'table' AND its.name NOT LIKE 'sqlite_%'";
        let mut all = self.0.prepare(all).unwrap();
        let all = all.query_map([], |row| {
            Ok(Column {
                table: row.get(0)?,
                name: row.get(1)?,
                is_text: row.get(2)?,
                is_in_the_key: row.get(3)?,
            })
        });
        all.unwrap().map(Result::unwrap).collect()
    }

    fn rows(&self) -> Rows {
        let mut found = Rows::new();
        let columns = self.columns();
        let tables: BTreeSet<_> = columns.iter().map(|it| &it.table).collect();
        for table in tables {
            let its: Vec<_> = columns.iter().filter(|it| it.table == *table).collect();
            let mut all = self.0.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let mut all = all.query([]).unwrap();
            while let Some(row) = all.next().unwrap() {
                let cells = its.iter().enumerate();
                let cells =
                    cells.map(|(at, it)| (it.name.clone(), shown(row.get_ref(at).unwrap())));
                let row: Row = cells.collect();
                let key = its.iter().filter(|it| it.is_in_the_key);
                let key = key.map(|it| row[&it.name].clone()).collect();
                found.insert((table.clone(), key), row);
            }
        }
        found
    }

    fn breaks(&self, column: &Column, row: &Row, odd: Odd) {
        self.0.pragma_update(None, "foreign_keys", false).unwrap();
        let unchecked = "ignore_check_constraints";
        self.0.pragma_update(None, unchecked, true).unwrap();
        let columns = self.columns().into_iter();
        let key = columns.filter(|it| it.table == column.table && it.is_in_the_key);
        let which = key.map(|it| format!("CAST(\"{0}\" AS TEXT) = '{1}'", it.name, row[&it.name]));
        let which: Vec<_> = which.chain(["true".to_owned()]).collect();
        let Column { table, name, .. } = column;
        let sql = format!(
            "UPDATE {table} SET \"{name}\" = {} WHERE {}",
            odd.sql,
            which.join(" AND ")
        );
        assert_eq!(self.0.execute(&sql, []).unwrap(), 1, "{sql}");
    }
}

impl Office {
    fn with(numbers: &[u64]) -> Self {
        let folder = meh_testing::TestDir::new();
        let those: Vec<_> = numbers.iter().map(|it| Those::numbered(*it)).collect();
        let path = folder.join("gateway.db");
        fill(&path, &those);
        Self {
            key: DeviceKey::generate(),
            full: fs::read(&path).unwrap(),
            those,
        }
    }

    fn copied(&self) -> Copy {
        let folder = meh_testing::TestDir::new();
        fs::write(folder.join("gateway.db"), &self.full).unwrap();
        put_builds(&folder, &self.those);
        Copy {
            folder,
            key: self.key.clone(),
        }
    }
}

impl Copy {
    fn database(&self) -> Database {
        Database(Connection::open(self.folder.join("gateway.db")).unwrap())
    }

    fn starts(&self) -> Gateway {
        let world = Elsewhere::usual(Internet::nowhere());
        opened(&self.folder, DeviceId::made_at(1), self.key.clone(), world)
    }

    fn goes_on(&self) -> Rows {
        let gateway = self.starts();
        let another = project(ProjectId::made_at(99), "another");
        gateway.set(another).unwrap();
        self.database().rows()
    }
}

fn becomes(row: Option<&Row>, column: &Column, odd: Odd) -> Unread {
    match row {
        None => Unread::Goes,
        Some(row) if row[&column.name] == odd.shows_as => Unread::Stays,
        Some(_) => Unread::IsMadeAnew,
    }
}

fn should_become(column: &Column, row: &Row, odd: Odd) -> Option<Unread> {
    if column.table == "kept" {
        let kind = ValueKind::ALL
            .iter()
            .find(|kind| kind.name() == row["kind"]);
        let kind = kind.expect("the fixture has only known kinds");
        return (column.name == "held").then_some(match kind.on_decode_error() {
            OnDecodeError::Delete if MADE_ANEW.contains(kind) => Unread::IsMadeAnew,
            OnDecodeError::Delete => Unread::Goes,
            OnDecodeError::Keep => Unread::Stays,
        });
    }
    if GOES_WHEN_NOTHING_HAS_IT.contains(&(&column.table, &column.name)) {
        return odd.is_text.then_some(Unread::Goes);
    }
    Some(match &*column.table {
        "install" => Unread::IsMadeAnew,
        _ => Unread::Stays,
    })
}

#[derive(Clone, Copy)]
struct Broken<'a> {
    column: &'a Column,
    key: &'a Key,
    row: &'a Row,
}

impl Broken<'_> {
    fn place(&self) -> String {
        place(&self.column.table, self.row)
    }

    fn may_take_its_own_along(&self) -> bool {
        self.column.is_in_the_key
    }

    fn turn(&self) -> (bool, bool, bool) {
        let is_a_setting = self.column.table == "settings";
        let its_kind = self.column.is_the_kind_kept();
        (self.may_take_its_own_along(), is_a_setting, its_kind)
    }

    fn key_now(&self, columns: &[Column], odd: Odd) -> Key {
        let in_key = columns.iter().filter(|it| it.table == self.column.table);
        let in_key = in_key.filter(|it| it.is_in_the_key);
        let now = in_key.map(|it| match it.name == self.column.name {
            true => odd.shows_as.to_owned(),
            false => self.row[&it.name].clone(),
        });
        (self.column.table.clone(), now.collect())
    }
}

fn one_of_each_place_at_a_time(all: Vec<Broken>) -> Vec<Vec<Broken>> {
    let mut rounds: BTreeMap<_, Vec<Broken>> = BTreeMap::new();
    let mut had: BTreeMap<_, usize> = BTreeMap::new();
    for one in all {
        let number = had.entry((one.turn(), one.place())).or_default();
        rounds.entry((one.turn(), *number)).or_default().push(one);
        *number += 1;
    }
    rounds.into_values().collect()
}

#[test]
fn the_gateway_starts_with_a_row_that_isnt_json_in_any_table() {
    starts_with_an_odd_row_in_any_table(NOT_JSON);
}

#[test]
fn the_gateway_starts_with_a_row_that_isnt_text_in_any_table() {
    starts_with_an_odd_row_in_any_table(NOT_TEXT);
}

fn starts_with_an_odd_row_in_any_table(odd: Odd) {
    let office = Office::with(&[1]);
    let copy = office.copied();
    let (columns, full) = (copy.database().columns(), copy.database().rows());
    let whole = copy.goes_on();
    for (key, row) in &full {
        assert!(whole.contains_key(key), "{key:?} goes by itself: {row:?}");
    }
    let mut all = vec![];
    for column in &columns {
        let its = full.iter().filter(|((table, _), _)| *table == column.table);
        let its: Vec<_> = its.collect();
        assert!(!its.is_empty(), "add {} to the fixture", column.table);
        let most = if column.is_the_kind_kept() {
            1
        } else {
            its.len()
        };
        let its = its.into_iter().take(most).filter(|_| column.is_text);
        all.extend(its.map(|(key, row)| Broken { column, key, row }));
    }
    let mut wrong = vec![];
    for round in one_of_each_place_at_a_time(all) {
        let copy = office.copied();
        for one in &round {
            copy.database().breaks(one.column, one.row, odd);
        }
        let after = copy.goes_on();
        for one in &round {
            let expected = should_become(one.column, one.row, odd);
            let is = becomes(after.get(&one.key_now(&columns, odd)), one.column, odd);
            if expected.is_some_and(|expected| is != expected) {
                let what = format!("{:?} with an odd {}", one.key, one.column.name);
                wrong.push(format!("{what}: {is:?}, not {expected:?}"));
            }
        }
        if round.iter().any(Broken::may_take_its_own_along) {
            continue;
        }
        let broken: BTreeSet<_> = round.iter().map(|one| one.key).collect();
        let lost = full.keys().filter(|key| !after.contains_key(*key));
        for key in lost.filter(|key| !broken.contains(key)) {
            wrong.push(format!("{key:?} went along with one of {broken:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

fn named(rows: &Rows, id: &str) -> BTreeSet<String> {
    let its = rows
        .iter()
        .filter(|(_, row)| row.values().any(|it| it.contains(id)));
    its.map(|((table, _), row)| place(table, row)).collect()
}

#[test]
fn nothing_names_what_was_removed_except_for_a_reason() {
    let office = Office::with(&[1, 2]);
    let [gone, stays] = office.those[..] else {
        panic!("two of each")
    };
    let before = office.copied().database().rows();
    let copy = office.copied();
    copy.goes_on();
    copy.starts().tick(now_ms());
    let whole = copy.database().rows();
    let kinds: BTreeSet<_> = before
        .iter()
        .map(|((table, _), row)| place(table, row))
        .collect();
    for kind in ValueKind::ALL {
        assert!(
            kinds.contains(&format!("kept: {}", kind.name())),
            "{kind:?}"
        );
    }
    let mut still = BTreeSet::new();
    for what in EVERY {
        let copy = office.copied();
        let gateway = copy.starts();
        let id = gone.id(what);
        assert!(!named(&before, &id).is_empty());
        let removes = Removes(what, gone);
        match what {
            Thread => {
                let caller = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
                let deleting_set = [gone.thread].into_iter().collect();
                let expected_artifacts = crate::components::artifacts::affected_for_delete(
                    &gateway.index(),
                    &deleting_set,
                )
                .into_iter()
                .map(|a| a.id)
                .collect();
                let asked = DeleteThreadWithArtifacts {
                    thread: gone.thread,
                    disposition: ArtifactDisposition::Delete,
                    expected_artifacts,
                };
                at_once(delete_thread_with_artifacts(gateway.clone(), caller, asked)).unwrap();
            }
            Device | Project | Profile | Connector => gateway.set(removes).unwrap(),
        }
        drop(gateway);
        copy.starts().tick(now_ms());
        let after = copy.database().rows();
        still.extend(named(&after, &id).into_iter().map(|place| (what, place)));
        for other in EVERY {
            let its = stays.id(other);
            assert_eq!(named(&after, &its), named(&whole, &its), "{other:?} stays");
        }
    }
    let listed = STILL_NAMED
        .iter()
        .map(|(what, place, _)| (*what, (*place).to_owned()));
    let listed: BTreeSet<_> = listed.collect();
    let (more, fewer) = (still.difference(&listed), listed.difference(&still));
    let more: Vec<_> = more.collect();
    let fewer: Vec<_> = fewer.collect();
    assert!(
        more.is_empty() && fewer.is_empty(),
        "still named: {more:#?}, and in STILL_NAMED without being so: {fewer:#?}"
    );
}

struct Removes(What, Those);

impl Setting for Removes {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        let Self(what, its) = self;
        match what {
            Device => state.remove_device(its.device),
            Project => state.remove_project(its.project),
            Profile => state.remove_profile(its.profile),
            Connector => drop(state.connectors.remove(&its.connector)),
            Thread => return Err(CantSet::Gone("thread")),
        }
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        format!("removed {:?}", self.0)
    }
}

#[test]
fn deleting_a_space_cleans_up_its_automations_and_runs() {
    let office = Office::with(&[1, 2]);
    let [gone, stays] = [office.those[0], office.those[1]];
    let copy = office.copied();
    let gateway = copy.starts();
    let caller = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
    let idx = gateway.index();
    let space_thread = idx.spaces[&gone.space].thread_id;
    let expected_artifacts = idx
        .artifacts
        .values()
        .filter(|a| a.owner == gone.thread || a.owner == space_thread)
        .map(|a| a.id)
        .collect();
    at_once(crate::workflows::spaces::delete_space_with_artifacts(
        gateway.clone(),
        caller,
        meh_link::api::spaces::DeleteSpaceWithArtifacts {
            space: gone.space,
            delete_children: true,
            expected_children: None,
            expected_artifacts,
            disposition: ArtifactDisposition::Delete,
        },
    ))
    .unwrap();
    drop(gateway);
    let after = copy.database().rows();
    for ((table, _), row) in &after {
        if matches!(table.as_str(), "automations" | "automation_runs") {
            let text: String = row.values().cloned().collect();
            assert!(
                !text.contains(&gone.space.to_string()),
                "deleted space still referenced in {table}: {row:?}"
            );
        }
    }
    let has_other = after.iter().any(|((table, _), row)| {
        table == "automations" && row.values().any(|v| v.contains(&stays.space.to_string()))
    });
    assert!(has_other, "other space's automation must remain untouched");
}
