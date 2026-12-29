use meh_proto::thread::ThreadTarget;
use rusqlite::Row;

pub fn write(target: ThreadTarget) -> [Option<String>; 3] {
    [
        target.project().map(|id| id.to_string()),
        target.space().map(|id| id.to_string()),
        target.chat().map(|id| id.to_string()),
    ]
}

pub fn read(row: &Row, at: usize) -> rusqlite::Result<Option<ThreadTarget>> {
    let column = |at| row.get::<_, Option<String>>(at);
    Ok(match (column(at)?, column(at + 1)?, column(at + 2)?) {
        (Some(project), None, None) => project.parse().ok().map(ThreadTarget::Project),
        (None, Some(space), None) => space.parse().ok().map(ThreadTarget::Space),
        (None, None, Some(chat)) => chat.parse().ok().map(ThreadTarget::Chat),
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

    pub fn without_new_columns(db: &Connection, table: &str) -> Table {
        let mut columns = texts(
            db,
            &format!(
                "SELECT name FROM pragma_table_xinfo('{table}') WHERE name NOT IN ('space', 'chat')"
            ),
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

    pub fn has_no_check(db: &Connection, table: &str) {
        let made = "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1";
        let made: String = db.query_row(made, [table], |row| row.get(0)).unwrap();
        assert!(!made.contains("CHECK"), "{made}");
        let broken = "SELECT count(*) FROM pragma_foreign_key_check";
        let broken: i64 = db.query_row(broken, [], |row| row.get(0)).unwrap();
        assert_eq!(broken, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::{ChatId, ProjectId, SpaceId};
    use rusqlite::Connection;

    #[test]
    fn a_target_is_read_as_it_was_written() {
        let db = Connection::open_in_memory().unwrap();
        let back = |its: [Option<String>; 3]| {
            let row = |row: &Row| read(row, 0);
            db.query_row("SELECT ?1, ?2, ?3", its, row).unwrap()
        };
        for target in [
            ProjectId::made_at(1).into(),
            SpaceId::made_at(2).into(),
            ChatId::made_at(3).into(),
        ] {
            assert_eq!(back(write(target)), Some(target));
        }
        let id = Some(ProjectId::made_at(1).to_string());
        assert_eq!(back([None, None, None]), None);
        assert_eq!(back([id.clone(), id.clone(), None]), None);
        assert_eq!(back([id.clone(), None, id.clone()]), None);
        assert_eq!(back([None, id.clone(), id]), None);
        assert_eq!(back([Some("p".into()), None, None]), None);
    }
}
