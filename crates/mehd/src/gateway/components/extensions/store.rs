use super::{
    Loaded,
    repositories::{Catalog, Catalogs},
};
use crate::{
    gateway::base::{
        Tx,
        db::{Stored, json, pair, parse, text, those_read},
        stored_values::{ValueKind, load_all, set},
    },
    migrate::Failure,
};
use meh_proto::extension::{InstalledExtension, Package};
use rusqlite::{Connection, OptionalExtension as _, Transaction};
use serde::Deserialize;
use std::collections::BTreeMap;

const TABLE: &str = "CREATE TABLE packages (
         mark TEXT PRIMARY KEY,
         package TEXT NOT NULL
     ) STRICT;";

#[derive(Deserialize)]
struct Row {
    package: Package,
}

pub fn packages_of_their_own(tx: &Transaction) -> Result<(), Failure> {
    tx.execute_batch(TABLE)?;
    let rows = {
        let mut all = tx.prepare("SELECT id, json FROM settings WHERE kind = 'extension'")?;
        let all = all.query_map([], |row| <(String, String)>::try_from(row))?;
        all.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, text) in rows {
        let Ok(Row { package }) = serde_json::from_str(&text) else {
            continue;
        };
        put(tx, &package.mark(), &package)?;
        let sql = "UPDATE settings SET json = json_set(json, '$.package', json(?2))
             WHERE kind = 'extension' AND id = ?1";
        tx.execute(
            sql,
            [id, json(&InstalledExtension::without_files(&package))],
        )?;
    }
    Ok(())
}

pub(super) fn packages(tx: &Tx) -> Stored<BTreeMap<String, Loaded>> {
    let all = "SELECT mark, package FROM packages";
    those_read(tx, "packages", all, [], |row| {
        let (mark, package) = pair(row)?;
        Ok((mark, Loaded::of(package)))
    })
}

pub(super) fn package(db: &Connection, mark: &str) -> Stored<Option<Package>> {
    let one = "SELECT package FROM packages WHERE mark = ?1";
    let found = db.query_row(one, [mark], |row| text(row, 0)).optional()?;
    found.map(|its| parse(&its)).transpose()
}

pub(super) fn catalogs(tx: &Tx) -> Stored<Catalogs> {
    load_all(tx, ValueKind::ExtensionCatalog)
}

pub(super) fn put_catalog(tx: &Tx, repository: &str, catalog: Option<&Catalog>) -> Stored<()> {
    set(tx, ValueKind::ExtensionCatalog, &repository, catalog)
}

pub(super) fn put(tx: &Transaction, mark: &str, package: &Package) -> rusqlite::Result<()> {
    let files = Package {
        release: None,
        ..package.clone()
    };
    let put = "INSERT INTO packages (mark, package) VALUES (?1, ?2)
               ON CONFLICT (mark) DO UPDATE SET package = excluded.package";
    tx.execute(put, [mark, &json(&files)])?;
    Ok(())
}

pub(super) fn keep_only(tx: &Tx, is_used: impl Fn(&str) -> bool) -> Stored<()> {
    let marks = {
        let mut all = tx.prepare("SELECT mark FROM packages")?;
        let all = all.query_map([], |row| text(row, 0))?;
        all.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for mark in marks.iter().filter(|mark| !is_used(mark)) {
        tx.execute("DELETE FROM packages WHERE mark = ?1", [mark])?;
    }
    Ok(())
}
