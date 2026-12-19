use crate::{
    gateway::base::{
        Tx,
        db::{Stored, json, parse},
    },
    migrate::Failure,
};
use meh_proto::extension::{Kept, Package};
use rusqlite::{OptionalExtension as _, Transaction};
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
        tx.execute(sql, [id, json(&Kept::without_files(&package))])?;
    }
    Ok(())
}

pub(super) fn packages(tx: &Tx) -> Stored<BTreeMap<String, Package>> {
    let mut all = tx.prepare("SELECT mark, package FROM packages")?;
    let all = all.query_map([], |row| <(String, String)>::try_from(row))?;
    all.map(|row| {
        let (mark, package) = row?;
        Ok((mark, parse(&package)?))
    })
    .collect()
}

pub(super) fn package(tx: &Tx, mark: &str) -> Stored<Option<Package>> {
    let one = "SELECT package FROM packages WHERE mark = ?1";
    let found = tx.query_row(one, [mark], |row| row.get::<_, String>(0));
    found.optional()?.map(|its| parse(&its)).transpose()
}

pub(super) fn put(tx: &Transaction, mark: &str, package: &Package) -> rusqlite::Result<()> {
    let files = Package {
        release: None,
        ..package.clone()
    };
    let put = "INSERT OR IGNORE INTO packages (mark, package) VALUES (?1, ?2)";
    tx.execute(put, [mark, &json(&files)])?;
    Ok(())
}

pub(super) fn keep_only(tx: &Tx, is_used: impl Fn(&str) -> bool) -> Stored<()> {
    let marks = {
        let mut all = tx.prepare("SELECT mark FROM packages")?;
        let all = all.query_map([], |row| row.get::<_, String>(0))?;
        all.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for mark in marks.iter().filter(|mark| !is_used(mark)) {
        tx.execute("DELETE FROM packages WHERE mark = ?1", [mark])?;
    }
    Ok(())
}
