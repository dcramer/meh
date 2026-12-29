use super::{AnyAction, Approval, Look};
use crate::{
    Gateway, Result,
    base::db::{Stored, json, parse},
};
use meh_daemon_common::packs::{
    MOST_BYTES,
    copy::{Copy, sum_of_all},
};
use meh_link::rpc::RpcError;
use meh_proto::{
    extension::Package,
    id::{PermissionId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension as _, params};
use std::{collections::BTreeMap, sync::Arc};

const MOST_KEPT: usize = 64 * 1024 * 1024;
const ISNT_THAT_VERSION: &str = "these files are from another version of the skill";
const TOO_MUCH_IS_KEPT: &str = "too much waits for an answer in all threads together. Tell the person, and ask again once they answered some of it";

pub const PACKAGES: &str = "CREATE TABLE permission_packages (
         permission TEXT PRIMARY KEY,
         mark TEXT NOT NULL,
         package TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE INDEX permission_packages_by_mark ON permission_packages (mark);";

pub const KEPT_FILES: &str = "CREATE TABLE permission_files (
         permission TEXT NOT NULL,
         kind TEXT NOT NULL,
         mark TEXT NOT NULL,
         content BLOB NOT NULL,
         PRIMARY KEY (permission, kind, mark)
     ) STRICT;
     CREATE INDEX permission_files_by_mark ON permission_files (kind, mark);
     INSERT INTO permission_files (permission, kind, mark, content)
         SELECT permission, 'extension', mark, CAST(package AS BLOB) FROM permission_packages;
     DROP TABLE permission_packages;";

#[derive(Clone, Copy)]
enum FileKind {
    Extension,
    Skill,
}

impl FileKind {
    fn name(self) -> &'static str {
        match self {
            Self::Extension => "extension",
            Self::Skill => "skill",
        }
    }
}

fn keep(
    db: &Connection,
    id: PermissionId,
    (kind, mark): (FileKind, &str),
    content: &[u8],
) -> Stored<()> {
    let keep = "INSERT INTO permission_files (permission, kind, mark, content)
                VALUES (?1, ?2, ?3, ?4)";
    db.execute(keep, params![id.to_string(), kind.name(), mark, content])?;
    Ok(())
}

#[cfg(test)]
pub fn keep_package(db: &Connection, id: PermissionId, package: &Package) -> Stored<()> {
    let its = (FileKind::Extension, &*package.mark());
    keep(db, id, its, json(package).as_bytes())
}

pub fn keep_files(
    db: &Connection,
    (id, thread): (PermissionId, ThreadId),
    action: &AnyAction,
) -> Result<()> {
    forget_files_without_request(db)?;
    let package = action.package();
    let package = package.map(|package| (package.mark(), json(package)));
    let sizes = action.skills.values().map(|its| its.len());
    let sizes = sizes.chain(package.iter().map(|(_, its)| its.len()));
    if sizes.sum::<usize>() > room(db, thread)? {
        return Err(RpcError::from(TOO_MUCH_IS_KEPT).into());
    }
    if let Some((mark, package)) = package {
        keep(db, id, (FileKind::Extension, &mark), package.as_bytes())?;
    }
    for (sum, written) in &action.skills {
        keep(db, id, (FileKind::Skill, sum), written)?;
    }
    Ok(())
}

fn room(db: &Connection, thread: ThreadId) -> Stored<usize> {
    let kept = "SELECT coalesce(sum(length(content)), 0) FROM permission_files
                WHERE permission IN (SELECT id FROM permissions WHERE thread != ?1
                    OR iif(json_valid(request), request ->> '$.progress.is', '') != 'waiting')";
    let kept: i64 = db.query_row(kept, [thread.to_string()], |row| row.get(0))?;
    Ok(MOST_KEPT.saturating_sub(kept as usize))
}

pub fn package_of_a_request(db: &Connection, mark: &str) -> Stored<Option<Package>> {
    let one = "SELECT content FROM permission_files WHERE kind = ?1 AND mark = ?2 LIMIT 1";
    let kind = FileKind::Extension.name();
    let found = db.query_row(one, [kind, mark], |row| row.get::<_, Vec<u8>>(0));
    let found = found.optional()?;
    let package = found.map(|its| parse::<Package>(&String::from_utf8_lossy(&its)));
    let package = package.transpose()?;
    Ok(package.filter(|package| package.to_fetch.is_none() && package.mark() == mark))
}

pub fn skill_of_a_request(db: &Connection, id: PermissionId, sum: &str) -> Stored<Option<Vec<u8>>> {
    let one = "SELECT content FROM permission_files
               WHERE permission = ?1 AND kind = ?2 AND mark = ?3";
    let its = params![id.to_string(), FileKind::Skill.name(), sum];
    Ok(db.query_row(one, its, |row| row.get(0)).optional()?)
}

pub fn forget_files(db: &Connection, id: PermissionId) -> Stored<()> {
    let forget = "DELETE FROM permission_files WHERE permission = ?1";
    db.execute(forget, [id.to_string()])?;
    Ok(())
}

pub fn forget_files_without_request(db: &Connection) -> Stored<()> {
    let forget = "DELETE FROM permission_files
                  WHERE permission NOT IN (SELECT id FROM permissions)";
    db.execute(forget, [])?;
    Ok(())
}

pub type WrittenSkills = BTreeMap<String, Arc<[u8]>>;

pub struct SkillFiles {
    room: usize,
    unpacked_room: u64,
    all: WrittenSkills,
}

impl SkillFiles {
    fn with_room(room: usize) -> Self {
        Self {
            room,
            unpacked_room: MOST_BYTES,
            all: WrittenSkills::new(),
        }
    }

    pub fn add(&mut self, sum: &str, copy: &Copy) -> Result<()> {
        if self.all.contains_key(sum) {
            return Ok(());
        }
        if sum_of_all(&copy.sums()) != sum {
            return Err(RpcError::from(ISNT_THAT_VERSION).into());
        }
        let sizes = copy.files().values().map(|its| its.content.0.len() as u64);
        let unpacked_room = self.unpacked_room.checked_sub(sizes.sum());
        self.unpacked_room = unpacked_room.ok_or_else(|| {
            let most = MOST_BYTES / 1024 / 1024;
            RpcError::from(format!("these skills are over {most} MB together"))
        })?;
        let written = copy.written().map_err(|why| {
            RpcError::from(format!("the gateway couldn't keep these skills: {why}"))
        })?;
        let room = self.room.checked_sub(written.len());
        self.room = room.ok_or_else(|| RpcError::from(TOO_MUCH_IS_KEPT))?;
        self.all.insert(sum.to_owned(), written.into());
        Ok(())
    }

    pub fn needs(&self, sum: &str) -> Result<bool> {
        match self.all.contains_key(sum) {
            true => Ok(false),
            false if self.room == 0 => Err(RpcError::from(TOO_MUCH_IS_KEPT).into()),
            false => Ok(true),
        }
    }

    pub async fn with(mut self, sum: String, copy: Copy) -> Result<Self> {
        let adds = move || {
            self.add(&sum, &copy)?;
            Result::Ok(self)
        };
        let added = meh_telemetry::blocking(adds).await;
        added.map_err(|why| RpcError::from(why.to_string()))?
    }

    pub fn written(self) -> WrittenSkills {
        self.all
    }
}

impl Look {
    pub fn package_of_a_request(&self, mark: &str) -> Result<Option<Package>> {
        let Self { gateway } = self;
        gateway.with(|core| core.view().read(|db| package_of_a_request(db, mark)))
    }

    pub fn skill_of_a_request<A>(
        &self,
        approval: &Approval<A>,
        sum: &str,
    ) -> Result<Option<Vec<u8>>> {
        let Self { gateway } = self;
        let Some(id) = approval.request() else {
            return Ok(None);
        };
        gateway.with(|core| core.view().read(|db| skill_of_a_request(db, id, sum)))
    }

    pub async fn copy_of_a_skill<F>(&self, reads: impl FnOnce(Gateway) -> F) -> Result<Copy>
    where
        F: Future<Output = Result<Copy>>,
    {
        let Self { gateway } = self;
        reads(gateway.clone()).await
    }

    pub fn skill_files(&self, by: ThreadId) -> Result<SkillFiles> {
        let Self { gateway } = self;
        let room = gateway.with(|core| core.view().read(|db| room(db, by)))?;
        Ok(SkillFiles::with_room(room))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::packs::copy::tests::files;

    fn skill(text: &str) -> (String, Copy) {
        let copy = Copy::of(files(&[("SKILL.md", text, false)])).unwrap();
        (sum_of_all(&copy.sums()), copy)
    }

    async fn reads(room: usize, all: &BTreeMap<String, Copy>) -> (Result<WrittenSkills>, usize) {
        let mut read = 0;
        let mut files = SkillFiles::with_room(room);
        for (sum, copy) in all {
            if let Err(why) = files.needs(sum) {
                return (Err(why), read);
            }
            read += 1;
            files = match files.with(sum.clone(), copy.clone()).await {
                Ok(files) => files,
                Err(why) => return (Err(why), read),
            };
        }
        (Ok(files.written()), read)
    }

    #[tokio::test]
    async fn twenty_large_skills_stop_at_the_limit_without_reading_the_rest() {
        let two_mb = |at: u8| skill(&char::from(b'a' + at).to_string().repeat(2 * 1024 * 1024));
        let all: BTreeMap<_, _> = (0..20).map(two_mb).collect();
        let (kept, read) = reads(MOST_KEPT, &all).await;
        let why = kept.unwrap_err().to_string();
        assert!(why.contains("over 32 MB together"), "{why}");
        assert_eq!(read, 17);
    }

    #[tokio::test]
    async fn skills_stop_where_the_room_for_all_requests_ends() {
        let all: BTreeMap<_, _> = ["one", "two", "three"].map(skill).into();
        let (kept, read) = reads(MOST_KEPT, &all).await;
        let kept = kept.unwrap();
        assert_eq!((kept.len(), read), (3, 3));
        for (sum, written) in &kept {
            assert_eq!(Copy::read(written, sum).unwrap(), all[sum]);
        }
        let first = kept.values().next().unwrap().len();
        let (kept, read) = reads(first, &all).await;
        let why = kept.unwrap_err().to_string();
        assert!(why.contains("too much waits for an answer"), "{why}");
        assert_eq!(read, 1);
    }
}
