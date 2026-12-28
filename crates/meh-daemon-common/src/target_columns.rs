use meh_proto::thread::ThreadTarget;
use rusqlite::Row;

pub fn write(target: ThreadTarget) -> [Option<String>; 2] {
    [
        target.project().map(|id| id.to_string()),
        target.space().map(|id| id.to_string()),
    ]
}

pub fn read(row: &Row, at: usize) -> rusqlite::Result<Option<ThreadTarget>> {
    let (project, space): (Option<String>, Option<String>) = (row.get(at)?, row.get(at + 1)?);
    Ok(match (project, space) {
        (Some(project), None) => project.parse().ok().map(ThreadTarget::Project),
        (None, Some(space)) => space.parse().ok().map(ThreadTarget::Space),
        _ => None,
    })
}

#[cfg(any(test, feature = "test"))]
pub mod table_checks {
    use rusqlite::{Connection, Row, types::Value};

    #[derive(Debug, PartialEq)]
    pub struct Table {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
        indexes: Vec<(String, String)>,
    }

    fn texts(db: &Connection, sql: &str) -> Vec<String> {
        let mut query = db.prepare(sql).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    pub fn without_space(db: &Connection, table: &str) -> Table {
        let mut columns = texts(
            db,
            &format!("SELECT name FROM pragma_table_xinfo('{table}') WHERE name != 'space'"),
        );
        columns.sort();
        let all = format!("SELECT {} FROM {table}", columns.join(", "));
        let mut query = db.prepare(&all).unwrap();
        let row = |row: &Row| (0..columns.len()).map(|at| row.get(at)).collect();
        let rows = query.query_map([], row).unwrap();
        let rows = rows.collect::<rusqlite::Result<_>>().unwrap();
        let about = |what: &str| {
            let its = format!(
                "SELECT {what} FROM sqlite_schema WHERE type = 'index' AND tbl_name = '{table}'
                     AND sql IS NOT NULL ORDER BY name"
            );
            let words = |sql: String| sql.split_whitespace().collect::<Vec<_>>().join(" ");
            texts(db, &its).into_iter().map(words).collect::<Vec<_>>()
        };
        let indexes = about("name").into_iter().zip(about("sql")).collect();
        Table {
            columns,
            rows,
            indexes,
        }
    }

    pub fn takes_exactly_one(db: &Connection, table: &str) {
        for neither_or_both in ["project = NULL", "space = 's'"] {
            let change = format!("UPDATE {table} SET {neither_or_both}");
            let error = db.execute(&change, []).unwrap_err().to_string();
            assert!(error.contains("CHECK constraint failed"), "{error}");
        }
        let broken = "SELECT count(*) FROM pragma_foreign_key_check";
        let broken: i64 = db.query_row(broken, [], |row| row.get(0)).unwrap();
        assert_eq!(broken, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::{ProjectId, SpaceId};
    use rusqlite::Connection;

    #[test]
    fn a_target_is_read_as_it_was_written() {
        let db = Connection::open_in_memory().unwrap();
        let back = |its: [Option<String>; 2]| {
            let row = |row: &Row| read(row, 0);
            db.query_row("SELECT ?1, ?2", its, row).unwrap()
        };
        for target in [ProjectId::made_at(1).into(), SpaceId::made_at(2).into()] {
            assert_eq!(back(write(target)), Some(target));
        }
        let id = Some(ProjectId::made_at(1).to_string());
        assert_eq!(back([None, None]), None);
        assert_eq!(back([id.clone(), id]), None);
        assert_eq!(back([Some("p".into()), None]), None);
    }
}
