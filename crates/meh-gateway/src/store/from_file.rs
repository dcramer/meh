#[cfg(any(test, feature = "test"))]
pub mod tests;

use super::super::base::secrets::TABLES;
use meh_daemon_common::{migrate::Failure, private};
use rusqlite::{Connection, Transaction};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

pub const FILE: &str = "secrets.json";

pub fn step(tx: &Transaction) -> Result<(), Failure> {
    tx.execute_batch(TABLES)?;
    let Some(file) = beside(tx) else {
        return Ok(());
    };
    let held: BTreeMap<String, String> = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| io::Error::other(format!("{} is damaged", file.display())))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut put = tx.prepare("INSERT INTO secrets (name, value) VALUES (?1, ?2)")?;
    for (name, value) in held {
        put.execute([name, value])?;
    }
    Ok(())
}

fn beside(db: &Connection) -> Option<PathBuf> {
    let path = db.path().filter(|path| !path.is_empty())?;
    Some(Path::new(path).with_file_name(FILE))
}

pub fn forget(database: &Path) -> io::Result<()> {
    let file = database.with_file_name(FILE);
    if !file.exists() {
        return Ok(());
    }
    private::remove(&file)?;
    private::bring_folder_to_disk(&file)
}
