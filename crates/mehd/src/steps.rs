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
    use std::{fs, path::Path};

    const WRITE: &str = "MEH_WRITE_TYPES";
    const LIST: &str = "src/steps.txt";

    #[test]
    fn steps_that_shipped_stay_as_they_were() {
        let list = super::list().unwrap();
        let file = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(LIST);
        if std::env::var_os(WRITE).is_some() {
            fs::write(&file, &list).unwrap();
        }
        let kept = fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(
            kept, list,
            "add a step instead of changing one. {WRITE}=1 writes {LIST}"
        );
    }
}
