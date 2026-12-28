use super::Look;
use crate::gateway::{
    Result,
    base::db::{Stored, json, parse, text},
};
use meh_proto::{
    extension::Package,
    id::{PermissionId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension as _, params};

const MOST_KEPT: usize = 64 * 1024 * 1024;

pub const PACKAGES: &str = "CREATE TABLE permission_packages (
         permission TEXT PRIMARY KEY,
         mark TEXT NOT NULL,
         package TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE INDEX permission_packages_by_mark ON permission_packages (mark);";

pub fn keep_package(db: &Connection, id: PermissionId, package: &Package) -> Stored<()> {
    forget_packages_without_request(db)?;
    let keep = "INSERT INTO permission_packages (permission, mark, package) VALUES (?1, ?2, ?3)";
    let row = params![id.to_string(), package.mark(), json(package)];
    db.execute(keep, row)?;
    Ok(())
}

pub fn has_room_for(db: &Connection, thread: ThreadId, package: &Package) -> Stored<bool> {
    let kept = "SELECT coalesce(sum(octet_length(package)), 0) FROM permission_packages
                WHERE permission IN (SELECT id FROM permissions WHERE thread != ?1)";
    let kept: i64 = db.query_row(kept, [thread.to_string()], |row| row.get(0))?;
    Ok(kept as usize + json(package).len() <= MOST_KEPT)
}

pub fn package_of_a_request(db: &Connection, mark: &str) -> Stored<Option<Package>> {
    let one = "SELECT package FROM permission_packages WHERE mark = ?1 LIMIT 1";
    let found = db.query_row(one, [mark], |row| text(row, 0)).optional()?;
    let package: Option<Package> = found.map(|its| parse(&its)).transpose()?;
    Ok(package.filter(|package| package.to_fetch.is_none() && package.mark() == mark))
}

pub fn forget_package(db: &Connection, id: PermissionId) -> Stored<()> {
    let forget = "DELETE FROM permission_packages WHERE permission = ?1";
    db.execute(forget, [id.to_string()])?;
    Ok(())
}

pub fn forget_packages_without_request(db: &Connection) -> Stored<()> {
    let forget = "DELETE FROM permission_packages
                  WHERE permission NOT IN (SELECT id FROM permissions)";
    db.execute(forget, [])?;
    Ok(())
}

impl Look {
    pub fn package_of_a_request(&self, mark: &str) -> Result<Option<Package>> {
        let Self { gateway } = self;
        gateway.with(|core| core.view().read(|db| package_of_a_request(db, mark)))
    }
}
