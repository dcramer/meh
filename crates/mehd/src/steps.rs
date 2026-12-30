use crate::store;
use meh_daemon_common::migrate::{Step, short_sum};
use meh_gateway as gateway;
use rusqlite::Connection;

const ALL: [(&str, &[Step]); 3] = [
    ("threads", &store::STEPS),
    ("output", &store::OUTPUT_STEPS),
    ("gateway", &gateway::STEPS),
];

pub fn list() -> Result<String, meh_daemon_common::migrate::MigrateError> {
    let mut lines = String::new();
    for (name, steps) in ALL {
        let mut db = Connection::open_in_memory()?;
        for (at, step) in steps.iter().enumerate() {
            meh_daemon_common::migrate::migrate(&mut db, None, &steps[..=at])?;
            let all = "SELECT coalesce(group_concat(sql, ';' ORDER BY type, name), '')
                       FROM sqlite_schema";
            let shape: String = db.query_row(all, [], |row| row.get(0))?;
            let (shape, does) = (short_sum(&shape), step.does());
            lines += &format!("{name} {} {shape} {does}\n", at + 1);
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, fs, path::Path};

    const WRITE: &str = "MEH_WRITE_TYPES";
    const LIST: &str = "src/steps.txt";

    fn can_append_only(kept: &str, list: &str) -> bool {
        let mut by_db = BTreeMap::<&str, Vec<&str>>::new();
        for line in list.lines().filter(|line| !line.is_empty()) {
            let Some((db, _)) = line.split_once(' ') else {
                return false;
            };
            by_db.entry(db).or_default().push(line);
        }
        let mut kept_by_db = BTreeMap::<&str, Vec<&str>>::new();
        for line in kept.lines().filter(|line| !line.is_empty()) {
            let Some((db, _)) = line.split_once(' ') else {
                return false;
            };
            kept_by_db.entry(db).or_default().push(line);
        }
        !kept_by_db.is_empty()
            && kept_by_db.into_iter().all(|(db, old_lines)| {
                by_db
                    .get(db)
                    .is_some_and(|new_lines| new_lines.starts_with(&old_lines))
            })
    }

    #[test]
    fn steps_that_shipped_stay_as_they_were() {
        let list = super::list().unwrap();
        let file = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(LIST);
        let kept = fs::read_to_string(&file).ok();
        if std::env::var_os(WRITE).is_some()
            && let Some(existing) = kept.as_deref()
            && can_append_only(existing, &list)
        {
            fs::write(&file, &list).unwrap();
            return;
        }
        let kept = kept.unwrap_or_default();
        assert_eq!(
            kept, list,
            "add a step instead of changing one. mise types (or {WRITE}=1) appends new steps to {LIST}"
        );
    }

    #[test]
    fn append_only_guard_refuses_changed_or_removed_shipped_steps() {
        let before = "threads 1 aaa one\nthreads 2 bbb two\ngateway 1 ccc init\n";
        let appended = "threads 1 aaa one\nthreads 2 bbb two\nthreads 3 ddd three\ngateway 1 ccc init\ngateway 2 eee more\n";
        let mutated = "threads 1 aaa one\nthreads 2 xxx two\ngateway 1 ccc init\n";
        let removed = "threads 1 aaa one\ngateway 1 ccc init\n";
        let dropped_db = "threads 1 aaa one\nthreads 2 bbb two\n";
        assert!(can_append_only(before, before));
        assert!(can_append_only(before, appended));
        assert!(!can_append_only("", appended));
        assert!(!can_append_only("\n", appended));
        assert!(!can_append_only(before, mutated));
        assert!(!can_append_only(before, removed));
        assert!(!can_append_only(before, dropped_db));
    }
}
