use rusqlite::Connection;
use std::path::Path;

pub const TABLES: [(&str, &str); 2] = [("secrets", "true"), ("ending", "true")];

pub fn may_exist_in(database: &Path) -> bool {
    may_have_rows(database, &TABLES)
}

pub fn may_have_rows(database: &Path, tables: &[(&str, &str)]) -> bool {
    database.exists() && count(database, tables).is_none_or(|count| count > 0)
}

fn count(database: &Path, tables: &[(&str, &str)]) -> Option<i64> {
    let db = Connection::open(database).ok()?;
    let count = |(table, which): &(&str, &str)| match has_table(&db, table).ok()? {
        false => Some(0),
        true => {
            let all = format!("SELECT count(*) FROM {table} WHERE {which}");
            db.query_row(&all, [], |row| row.get(0)).ok()
        }
    };
    tables.iter().map(count).sum()
}

pub fn has_table(db: &Connection, table: &str) -> rusqlite::Result<bool> {
    let is_there = "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = ?1)";
    db.query_row(is_there, [table], |row| row.get(0))
}
