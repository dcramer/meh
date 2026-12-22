use crate::{gateway, migrate::Step, store};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

const ALL: [(&str, &[Step]); 3] = [
    ("threads", &store::STEPS),
    ("output", &store::OUTPUT_STEPS),
    ("gateway", &gateway::STEPS),
];

pub fn list() -> Result<String, crate::migrate::MigrateError> {
    let mut lines = String::new();
    for (name, steps) in ALL {
        let mut db = Connection::open_in_memory()?;
        for (at, step) in steps.iter().enumerate() {
            crate::migrate::migrate(&mut db, None, &steps[..=at])?;
            let all = "SELECT coalesce(group_concat(sql, ';' ORDER BY type, name), '')
                       FROM sqlite_schema";
            let shape: String = db.query_row(all, [], |row| row.get(0))?;
            let (shape, does) = (short_sum(&shape), step.does());
            lines += &format!("{name} {} {shape} {does}\n", at + 1);
        }
    }
    Ok(lines)
}

pub fn short_sum(sql: &str) -> String {
    let hash = Sha256::digest(sql.split_whitespace().collect::<Vec<_>>().join(" "));
    let start = hash.iter().take(4);
    start.map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    const WRITE: &str = "MEH_WRITE_TYPES";
    const LIST: &str = "src/steps.txt";

    #[test]
    fn steps_that_shipped_stay_as_they_were() {
        let list = super::list().unwrap();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(LIST);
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
