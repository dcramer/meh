use crate::{
    disk_reserve::{check_room, describe_write_error},
    home::Home,
    log_error, now_ms, private, stored_secrets,
};
pub use meh_link::release::STAYS_UP;
use meh_link::{
    api::NewVersion,
    release::{Channel, Version},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub const REACHES_WITHIN: Duration = Duration::from_secs(5 * 60);
const STARTS: u32 = 3;
const GATEWAY: &str = "gateway.db";
const SECRETS: &str = "secrets.json";
const THREADS: &str = "threads.db";
const THREADS_RESTORED: &str = "threads-restored";
const PARTIAL: &str = "partial";
const TO_FORGET: &str = "forget-the-gateway";
const GOES_BACK: &str = "-goes-back";
const TRIAL: &str = "trial.json";
const REST: Duration = Duration::from_secs(24 * 60 * 60);
const BACKUP: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    from: String,
    to: String,
    starts: u32,
    agents: BTreeSet<String>,
    #[serde(default)]
    sum: String,
    #[serde(default)]
    goes_back: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    pub version: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub did: Option<String>,
    pub at_ms: u64,
    #[serde(default)]
    pub sum: String,
    #[serde(default)]
    never_ran: bool,
    #[serde(default)]
    tries_again: bool,
}

impl Failed {
    pub fn to_install(version: Version, is_for: Channel, sum: &str, why: String) -> Self {
        Self {
            version: version.to_string(),
            why,
            did: None,
            at_ms: now_ms(),
            sum: sum.to_owned(),
            never_ran: true,
            tries_again: is_for == Channel::Stable,
        }
    }

    fn again_ms(&self) -> u64 {
        self.at_ms + REST.as_millis() as u64
    }

    fn is_recent(&self) -> bool {
        now_ms() < self.again_ms()
    }

    pub fn told(self) -> NewVersion {
        let again_ms = self.tries_again.then(|| self.again_ms());
        NewVersion {
            problem: Some(match self.never_ran {
                true => format!("Update failed: {}", self.why),
                false => format!("It went back, because {}", self.why),
            }),
            version: self.version,
            sum: self.sum,
            rolled_back: self.did,
            failed_ms: Some(self.at_ms),
            again_ms,
            never_ran: self.never_ran,
        }
    }
}

pub struct LastFailure {
    file: PathBuf,
    failed: Option<Failed>,
}

impl LastFailure {
    pub fn of(home: &Home) -> Self {
        let file = folder(home).join("failed.json");
        let failed = load(&file);
        Self { file, failed }
    }

    pub fn note(&mut self, failed: Failed) -> bool {
        let saved = save(&self.file, &failed);
        self.failed = Some(failed);
        log_error("couldn't save why an update failed", saved).is_some()
    }

    fn recent(&self) -> Option<&Failed> {
        self.failed.as_ref().filter(|failed| failed.is_recent())
    }

    pub fn keeps_back(&self, sum: &str) -> Option<&Failed> {
        self.recent()
            .filter(|failed| failed.never_ran && failed.sum == sum)
    }

    pub fn one_to_tell(&self, offered: Option<Version>) -> Option<&Failed> {
        let is_over = |version: Version| {
            let is_withdrawn = version.is_release() && offered.is_some_and(|it| it < version);
            version < Version::own() || is_withdrawn
        };
        let is_told = |failed: &&Failed| {
            let version = failed.version.parse::<Version>();
            !failed.tries_again && !version.is_ok_and(is_over)
        };
        self.recent().filter(is_told)
    }
}

fn folder(home: &Home) -> PathBuf {
    home.0.join("updates")
}

fn load<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn save(file: &Path, what: &impl Serialize) -> io::Result<()> {
    let text = serde_json::to_vec(what)?;
    write_atomically(file, |beside| fs::write(beside, &text))
}

fn write_atomically(file: &Path, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let beside = file.with_extension("new");
    let written = write(&beside)
        .and_then(|()| fs::File::open(&beside)?.sync_all())
        .and_then(|()| fs::rename(&beside, file));
    if let Err(error) = &written {
        tracing::warn!("exception.message" = %error, file = %file.display(), "couldn't write a file");
        let _ = fs::remove_file(&beside);
    } else {
        let safe = private::bring_folder_to_disk(file);
        log_error("couldn't bring a folder to disk", safe);
    }
    written
}

pub fn install(home: &Home, own: &Path, program: &Path, to: Version, sum: &str) -> io::Result<()> {
    let both = own.metadata()?.len() + program.metadata()?.len();
    for place in [&home.0, own.parent().unwrap_or(own)] {
        check_room(place, both)?;
    }
    let placed = begin_trial(home, own, to, sum).and_then(|()| replace(program, own));
    if placed.is_err() {
        for file in [TRIAL, "previous"] {
            let _ = fs::remove_file(folder(home).join(file));
        }
    }
    placed
}

pub fn begin_trial(home: &Home, own: &Path, to: Version, sum: &str) -> io::Result<()> {
    let folder = folder(home);
    fs::create_dir_all(&folder)?;
    archive_backup(home, to)?;
    replace(own, &folder.join("previous"))?;
    let agents = fs::read_dir(home.0.join("agents"));
    let agents = agents.into_iter().flatten().flatten();
    let trial = Trial {
        from: Version::own().to_string(),
        to: to.to_string(),
        starts: 0,
        agents: agents
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect(),
        sum: sum.to_owned(),
        goes_back: None,
    };
    save(&folder.join(TRIAL), &trial)
}

fn archive_backup(home: &Home, version: Version) -> io::Result<()> {
    let kept = backup_folder(home, &version.to_string());
    delete_secrets_in(&kept);
    let aside = backup_folder(home, &format!("{version}-{}", now_ms()));
    match fs::rename(&kept, aside) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(()) => private::bring_folder_to_disk(&kept),
    }
}

fn end_trial(home: &Home) -> io::Result<()> {
    let trial = folder(home).join(TRIAL);
    private::remove(&trial)?;
    private::bring_folder_to_disk(&trial)
}

pub fn is_on_trial(home: &Home) -> bool {
    let trial: Option<Trial> = load(&folder(home).join(TRIAL));
    trial.is_some_and(|trial| trial.to == Version::own().to_string())
}

pub fn agents(home: &Path) -> BTreeSet<String> {
    let trial: Option<Trial> = load(&home.join("updates/trial.json"));
    trial.map(|trial| trial.agents).unwrap_or_default()
}

fn backup_folder(home: &Home, version: &str) -> PathBuf {
    folder(home).join(format!("before-{version}"))
}

fn rollback_folder(home: &Home, version: &str) -> PathBuf {
    backup_folder(home, &format!("{version}{GOES_BACK}"))
}

impl Trial {
    pub fn resume(home: &Home) -> Option<Self> {
        let file = folder(home).join(TRIAL);
        let mut trial: Self = load(&file)?;
        if trial.to != Version::own().to_string() {
            let _ = fs::remove_file(file);
            return None;
        }
        home.disk_reserve().make_room();
        if rollback_folder(home, &trial.to).exists() {
            let stopped = || "stopped while it went back".to_owned();
            trial.goes_back.get_or_insert_with(stopped);
            return Some(trial);
        }
        trial.starts += 1;
        let _ = save(&file, &trial);
        Some(trial)
    }

    pub fn is_hopeless(&self) -> Option<String> {
        let stops = || (self.starts > STARTS).then(|| format!("stopped {STARTS} times"));
        self.goes_back.clone().or_else(stops)
    }

    pub fn was_stopped(&self, home: &Home) {
        let file = folder(home).join(TRIAL);
        let is_still_on = load::<Self>(&file).is_some_and(|trial| trial == *self);
        if is_still_on {
            let starts = self.starts.saturating_sub(1);
            let _ = save(
                &file,
                &Self {
                    starts,
                    ..self.clone()
                },
            );
        }
    }

    pub fn pass(&self, home: &Home) -> io::Result<()> {
        let trial = folder(home).join(TRIAL);
        private::remove(&trial)?;
        let safe = private::bring_folder_to_disk(&trial);
        log_error("couldn't bring a folder to disk", safe);
        tracing::info!("{} works, so {} isn't needed", self.to, self.from);
        let _ = fs::remove_file(folder(home).join("failed.json"));
        delete_old_backups(home);
        Ok(())
    }

    pub fn give_up(&self, home: &Home, own: &Path, did: &str) -> io::Result<()> {
        let folder = folder(home);
        let failed = Failed {
            version: self.to.clone(),
            why: format!("it {did}"),
            did: Some(did.to_owned()),
            at_ms: now_ms(),
            sum: self.sum.clone(),
            never_ran: false,
            tries_again: false,
        };
        let mut last = LastFailure::of(home);
        let is_noted = last.note(failed.clone());
        let decided = Self {
            goes_back: Some(did.to_owned()),
            ..self.clone()
        };
        if !rollback_folder(home, &self.to).exists() {
            let _ = save(&folder.join(TRIAL), &decided);
        }
        delete_partial_backups(home);
        let program = copy_beside(&folder.join("previous"), own)?;
        restore(home, &self.to)?;
        fs::rename(&program, own)?;
        private::bring_folder_to_disk(own)?;
        private::remove(&program)?;
        delete_gateway_backups(home);
        if !is_noted {
            last.note(failed);
        }
        end_trial(home)?;
        finish_rollback(home)
    }
}

pub fn replace(new: &Path, own: &Path) -> io::Result<()> {
    write_atomically(own, |beside| fs::copy(new, beside).map(drop))
}

fn copy_beside(program: &Path, own: &Path) -> io::Result<PathBuf> {
    let beside = own.with_extension("new");
    private::remove(&beside)?;
    if fs::hard_link(program, &beside).is_err() {
        write_atomically(&beside, |half| fs::copy(program, half).map(drop))?;
    }
    Ok(beside)
}

fn restore_file(file: &Path, own: &Path) -> io::Result<()> {
    match fs::rename(file, own) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            replace(file, own)?;
            private::remove(file)
        }
        moved => moved.and_then(|()| private::bring_folder_to_disk(own)),
    }
}

fn check_room_beside<'a>(
    own: &Path,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> io::Result<()> {
    let there = own.parent().unwrap_or(own);
    let disk = there.metadata()?.dev();
    let mut from_another_disk = 0;
    for file in files {
        let about = file.metadata()?;
        if about.dev() != disk {
            from_another_disk += about.len();
        }
    }
    match from_another_disk {
        0 => Ok(()),
        size => check_room(there, size),
    }
}

pub fn move_secrets_to_backup(home: &Path) -> io::Result<()> {
    let own = home.join(SECRETS);
    if !own.exists() {
        return Ok(());
    }
    let folder = backup_folder(&Home(home.to_owned()), &Version::own().to_string());
    fs::create_dir_all(&folder)?;
    let nothing = folder.join(GATEWAY);
    if !nothing.exists() {
        private::make_empty(&nothing)?;
    }
    back_up_secrets(home, &folder)?;
    private::remove(&own)?;
    private::bring_folder_to_disk(&own)?;
    tracing::warn!(to = %folder.display(), "there's no database, so its secrets were put aside");
    Ok(())
}

pub fn has_backup(file: &Path) -> bool {
    let (Some(home), Some(name)) = (file.parent(), file.file_name()) else {
        return false;
    };
    let home = Home(home.to_owned());
    is_on_trial(&home)
        && backup_folder(&home, &Version::own().to_string())
            .join(name)
            .is_file()
}

pub fn back_up(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    let (Some(home), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let updates = home.join("updates");
    let its = Home(home.to_owned());
    let folder = backup_folder(&its, &Version::own().to_string());
    let cannot = |error: io::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    fs::create_dir_all(&folder).map_err(cannot)?;
    if !has_backup(path) {
        let partial = updates.join(name).with_extension(PARTIAL);
        private::remove(&partial).map_err(cannot)?;
        check_room(&updates, size_of(db)?).map_err(|error| {
            let why = describe_write_error(&error);
            let what = format!("{} couldn't be copied: {why}", name.to_string_lossy());
            cannot(io::Error::new(error.kind(), what))
        })?;
        private::make_empty(&partial).map_err(cannot)?;
        if let Err(error) = db.execute("VACUUM INTO ?1", [partial.to_string_lossy()]) {
            private::remove_or_report(&partial);
            return Err(error);
        }
        let dated = date_after_other_backups(&its, &partial, Path::new(name));
        log_error("couldn't date a copy of a database", dated);
        finish_file(&partial, &folder.join(name)).map_err(cannot)?;
    }
    if name == GATEWAY && !has_backup(&home.join(SECRETS)) {
        back_up_secrets(home, &folder).map_err(cannot)?;
    }
    tracing::info!("kept {} as it was", name.to_string_lossy());
    Ok(())
}

pub fn size_of(db: &Connection) -> rusqlite::Result<u64> {
    let about = |what| db.pragma_query_value(None, what, |row| row.get::<_, i64>(0));
    let pages = about("page_count")? - about("freelist_count")?;
    Ok((pages * about("page_size")?).cast_unsigned())
}

fn date_after_other_backups(home: &Home, copy: &Path, name: &Path) -> io::Result<()> {
    let now = SystemTime::now();
    let others = backup_folders(home).filter_map(|kept| kept.join(name).metadata().ok());
    let dates = others.filter_map(|about| about.modified().ok());
    match dates.filter(|at| *at < now + BACKUP).max() {
        Some(last) if last >= now => fs::File::options()
            .write(true)
            .open(copy)?
            .set_modified(last + Duration::from_millis(1)),
        _ => Ok(()),
    }
}

fn back_up_secrets(home: &Path, folder: &Path) -> io::Result<()> {
    let (own, kept) = (home.join(SECRETS), folder.join(SECRETS));
    if !own.exists() {
        private::remove(&kept)?;
        return private::bring_folder_to_disk(&kept);
    }
    let partial = home.join("updates").join(SECRETS).with_extension(PARTIAL);
    private::make_empty(&partial)?;
    fs::write(&partial, fs::read(&own)?)?;
    finish_file(&partial, &kept)
}

fn finish_file(partial: &Path, whole: &Path) -> io::Result<()> {
    private::bring_to_disk(partial)?;
    fs::rename(partial, whole)?;
    private::bring_folder_to_disk(whole)?;
    whole.parent().map_or(Ok(()), private::bring_folder_to_disk)
}

fn restore(home: &Home, version: &str) -> io::Result<()> {
    let kept = backup_folder(home, version);
    if kept.try_exists()? {
        check_room_beside(&home.0.join(THREADS), &files_in(&kept)?)?;
        let its = kept.join(TRIAL);
        private::remove(&its)?;
        let named = fs::hard_link(folder(home).join(TRIAL), &its);
        log_error("couldn't note which update goes back", named);
        let going = rollback_folder(home, version);
        fs::rename(&kept, &going)?;
        private::bring_folder_to_disk(&going)?;
    }
    finish_rollback(home)
}

fn files_in(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let files = fs::read_dir(folder)?.map(|entry| Ok(entry?.path()));
    files.collect()
}

pub fn finish_rollback(home: &Home) -> io::Result<()> {
    let trial: Option<Trial> = load(&folder(home).join(TRIAL));
    for kept in list_backup_folders(home)? {
        let name = kept.file_name().unwrap_or_default().to_string_lossy();
        let Some(version) = name.strip_suffix(GOES_BACK) else {
            continue;
        };
        let is_its_own = trial.as_ref().is_some_and(|trial| {
            let began: Option<Trial> = load(&kept.join(TRIAL));
            backup_folder(home, &trial.to) == folder(home).join(version)
                && began.is_none_or(|began| began == *trial)
        });
        if !is_its_own {
            retire_rollback(home, &kept, version)?;
            continue;
        }
        let mut files = files_in(&kept)?;
        files.retain(|file| !file.ends_with(TRIAL));
        files.sort_by_key(|file| !file.ends_with(SECRETS));
        for file in files {
            let name = file.file_name().unwrap_or_default();
            if name == THREADS {
                let marker = folder(home).join(THREADS_RESTORED);
                write_atomically(&marker, |beside| fs::write(beside, b""))?;
            }
            let own = home.0.join(name);
            private::beside(&own).try_for_each(|file| private::remove(&file))?;
            private::bring_folder_to_disk(&own)?;
            restore_file(&file, &own)?;
        }
    }
    Ok(())
}

pub fn threads_were_restored(home: &Home) -> bool {
    folder(home).join(THREADS_RESTORED).exists()
}

pub fn clear_threads_restored(home: &Home) {
    let marker = folder(home).join(THREADS_RESTORED);
    let _ = private::remove(&marker);
    let _ = private::bring_folder_to_disk(&marker);
}

fn retire_rollback(home: &Home, kept: &Path, name: &str) -> io::Result<()> {
    let aside = folder(home).join(format!("{name}-{}", now_ms()));
    fs::rename(kept, &aside)?;
    private::bring_folder_to_disk(&aside)?;
    private::remove(&aside.join(TRIAL))?;
    if fs::remove_dir(&aside).is_err() {
        tracing::warn!(to = %aside.display(), "another mehd ran since it went back, so what was left of that was put aside");
    }
    Ok(())
}

fn list_backup_folders(home: &Home) -> io::Result<Vec<PathBuf>> {
    let mut all = match files_in(&folder(home)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => vec![],
        all => all?,
    };
    all.retain(|it| {
        let name = it.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with("before-")
    });
    Ok(all)
}

fn backup_folders(home: &Home) -> impl Iterator<Item = PathBuf> {
    list_backup_folders(home).into_iter().flatten()
}

pub fn delete_gateway_backups(home: &Home) {
    for kept in backup_folders(home) {
        private::remove_or_report(&kept.join(GATEWAY));
        private::remove_or_report(&kept.join(SECRETS));
    }
    private::remove_or_report(&folder(home).join(TO_FORGET));
}

pub fn delete_gateway_backups_after_trial(home: &Home) {
    if !is_on_trial(home) {
        return delete_gateway_backups(home);
    }
    let waits = fs::write(folder(home).join(TO_FORGET), "");
    log_error("couldn't save what to forget after an update", waits);
    if !is_on_trial(home) {
        delete_deferred_gateway_backups(home);
    }
}

fn delete_deferred_gateway_backups(home: &Home) {
    if folder(home).join(TO_FORGET).exists() {
        delete_gateway_backups(home);
    }
}

pub fn delete_gateway_backups_with_secrets(home: &Home) {
    backup_folders(home).for_each(|kept| delete_secrets_in(&kept));
}

fn delete_secrets_in(kept: &Path) {
    private::remove_or_report(&kept.join(SECRETS));
    let database = kept.join(GATEWAY);
    if stored_secrets::may_exist_in(&database) {
        private::remove_or_report(&database);
    }
}

pub fn delete_partial_backups(home: &Home) {
    for name in [GATEWAY, SECRETS, THREADS] {
        private::remove_or_report(&folder(home).join(name).with_extension(PARTIAL));
    }
    private::remove_or_report(&home.0.join(THREADS).with_extension("new"));
}

pub fn clean_up(home: &Home) {
    delete_partial_backups(home);
    delete_old_backups(home);
}

pub async fn delete_old_backups_daily(home: Home) {
    loop {
        tokio::time::sleep(REST).await;
        let its = home.clone();
        let _ = meh_telemetry::blocking(move || delete_old_backups(&its)).await;
    }
}

struct Backup {
    file: PathBuf,
    at: SystemTime,
    size: u64,
}

impl Backup {
    fn found(entry: &fs::DirEntry) -> Option<Self> {
        let about = entry.metadata().ok()?;
        Some(Self {
            file: entry.path(),
            at: about.modified().ok()?,
            size: about.len(),
        })
    }

    fn is(&self, name: &str) -> bool {
        self.file.ends_with(name)
    }

    fn replaces(&self, older: &Self) -> bool {
        let is_the_same = self.file.file_name() == older.file.file_name();
        is_the_same && !self.is(SECRETS) && self.size > 0 && self.at > older.at
    }

    fn delete(&self) {
        if self.is(GATEWAY) {
            private::remove_or_report(&self.file.with_file_name(SECRETS));
        }
        private::remove_or_report(&self.file);
    }
}

fn delete_old_backups(home: &Home) {
    let needed = is_on_trial(home).then(|| backup_folder(home, &Version::own().to_string()));
    let has_settled = needed.is_none();
    if has_settled {
        delete_deferred_gateway_backups(home);
    }
    let folders = backup_folders(home).filter(|folder| Some(folder) != needed.as_ref());
    let folders: Vec<_> = folders.collect();
    let now = SystemTime::now();
    let files = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok());
    let kept = files.flatten().flatten();
    let kept = kept.filter_map(|entry| Backup::found(&entry));
    let kept: Vec<_> = kept.filter(|it| it.at <= now).collect();
    for older in &kept {
        let is_old = now.duration_since(older.at).is_ok_and(|age| age > BACKUP);
        if is_old || has_settled && kept.iter().any(|newer| newer.replaces(older)) {
            older.delete();
        }
    }
    for folder in folders {
        let _ = fs::remove_dir(folder);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::migrate::migrate;

    pub fn kept(home: &Path, name: &str) -> PathBuf {
        backup_folder(&Home(home.to_owned()), &Version::own().to_string()).join(name)
    }

    fn home() -> meh_testing::Scoped<Home> {
        meh_testing::TestDir::new().holds(Home)
    }

    fn says(db: &Path) -> String {
        let db = Connection::open(db).unwrap();
        db.query_row("SELECT said FROM notes", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn what_a_gateway_kept_before_an_update_is_forgotten_with_the_rest() {
        let home = home();
        let kept = backup_folder(&home, "0.0.1");
        fs::create_dir_all(&kept).unwrap();
        let database = kept.join(GATEWAY);
        let keeps = |sql: &str| {
            let _ = fs::remove_file(&database);
            Connection::open(&database)
                .unwrap()
                .execute_batch(sql)
                .unwrap();
            for name in [SECRETS, "threads.db"] {
                fs::write(kept.join(name), "kept").unwrap();
            }
        };
        let left = || {
            assert!(kept.join("threads.db").exists());
            (database.exists(), kept.join(SECRETS).exists())
        };
        let with_secrets = "CREATE TABLE secrets (name TEXT); INSERT INTO secrets VALUES ('it')";
        keeps("CREATE TABLE changes (slot TEXT)");
        crate::gateway_transfer::delete_gateway_data(&home, true);
        assert_eq!(left(), (true, false), "it has settings and no secrets");
        keeps(with_secrets);
        crate::gateway_transfer::delete_gateway_data(&home, true);
        assert_eq!(left(), (false, false));
        for keeps_one in ["CREATE TABLE changes (slot TEXT)", with_secrets] {
            keeps(keeps_one);
            crate::gateway_transfer::delete_gateway_data(&home, false);
            assert_eq!(left(), (false, false));
        }
    }

    #[test]
    fn one_that_doesnt_work_makes_way_with_the_stores_as_they_were() {
        let home = home();
        let (own, store) = (home.0.join("mehd"), home.0.join("threads.db"));
        fs::write(&own, "the old one").unwrap();
        fs::create_dir_all(home.0.join("agents/codex-1")).unwrap();
        begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        assert_eq!(agents(&home.0), ["codex-1".to_owned()].into());
        fs::write(&own, "the new one").unwrap();

        let trial = Trial::resume(&home).unwrap();
        let db = Connection::open(&store).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.execute_batch("CREATE TABLE notes (said TEXT); INSERT INTO notes VALUES ('old')")
            .unwrap();
        back_up(&db, &store).unwrap();
        db.execute_batch("UPDATE notes SET said = 'new'").unwrap();
        std::mem::forget(db);
        trial
            .give_up(&home, &own, "can't reach the gateway")
            .unwrap();

        assert_eq!(fs::read_to_string(&own).unwrap(), "the old one");
        assert_eq!(says(&store), "old");
        let last = LastFailure::of(&home);
        let failed = last.one_to_tell(None).unwrap();
        assert_eq!(failed.did.as_deref(), Some("can't reach the gateway"));
        assert_eq!(
            failed.why, "it can't reach the gateway",
            "for an older mehd"
        );
        assert_eq!(
            last.keeps_back("its sum"),
            None,
            "its gateway says when it comes again"
        );
        assert_eq!(Trial::resume(&home), None);
    }

    fn everything_in(db: &Path) -> Vec<String> {
        let db = Connection::open(db).unwrap();
        let version: i64 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let mut all = vec![format!("version {version}")];
        let tables = "SELECT name FROM sqlite_schema WHERE type = 'table'
                      AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name";
        let mut tables = db.prepare(tables).unwrap();
        let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
        for table in tables.map(Result::unwrap) {
            let mut rows = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns = rows.column_count();
            let mut rows = rows.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let row: Vec<_> = (0..columns).map(|at| row.get_ref(at).unwrap()).collect();
                all.push(format!("{table}: {row:?}"));
            }
        }
        all
    }

    #[test]
    fn going_back_from_the_new_shape_brings_back_each_database_by_itself() {
        let old = r#"{"extensions": {"tools.meh": {"api": 3, "settings": true}}}"#;
        let new = r#"{"extensions": {"tools.meh": {"api": 11, "settings": {}}}}"#;
        let manifests = |shape: &str| {
            let shape = shape.replace('\'', "''");
            let gateway = format!(
                "INSERT OR REPLACE INTO settings VALUES ('extension', 'own:acme', '{shape}');
                 DELETE FROM packages;
                 INSERT INTO packages VALUES ('mark of {}', '{shape}');
                 INSERT OR REPLACE INTO secrets (name, value, since_ms)
                     VALUES ('account/own:acme', '{shape}', 1);",
                shape.len()
            );
            let threads = format!("INSERT OR REPLACE INTO settings VALUES ('tried', '{shape}');");
            [(GATEWAY, gateway), (THREADS, threads)]
        };
        let opens = |name: &str, path: &Path| match name {
            GATEWAY => drop(crate::gateway::OpenStore::open(path).unwrap()),
            _ => drop(crate::store::Store::open(path).unwrap()),
        };
        for ((name, before), (_, after)) in manifests(old).into_iter().zip(manifests(new)) {
            let home = home();
            let path = home.0.join(name);
            let steps = match name {
                GATEWAY => &crate::gateway::STEPS[..],
                _ => &crate::store::STEPS[..],
            };
            let mut db = Connection::open(&path).unwrap();
            db.pragma_update(None, "journal_mode", "WAL").unwrap();
            migrate(&mut db, None, &steps[..steps.len() - 1]).unwrap();
            db.execute_batch(&before).unwrap();
            drop(db);
            let was = everything_in(&path);

            let (own, trial) = on_trial(&home);
            opens(name, &path);
            let db = Connection::open(&path).unwrap();
            db.execute_batch(&after).unwrap();
            drop(db);
            assert_ne!(everything_in(&path), was, "{name}");
            trial.give_up(&home, &own, "can't start").unwrap();
            assert_eq!(everything_in(&path), was, "{name}");
        }
    }

    #[test]
    fn going_back_never_restores_what_an_earlier_build_of_that_number_kept() {
        let home = home();
        let (own, store) = (home.0.join("mehd"), home.0.join("threads.db"));
        fs::write(&own, "the old one").unwrap();
        let kept = backup_folder(&home, &Version::own().to_string());
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join("threads.db"), "from last week").unwrap();
        fs::write(&store, "from today").unwrap();

        begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        let trial = Trial::resume(&home).unwrap();
        trial.give_up(&home, &own, "crashed").unwrap();
        assert_eq!(fs::read_to_string(&store).unwrap(), "from today");
        let last = LastFailure::of(&home);
        let failed = last.one_to_tell(None).unwrap();
        assert_eq!(failed.did.as_deref(), Some("crashed"));
        assert_eq!(failed.sum, "its sum");
    }

    #[test]
    fn whichever_step_fails_the_old_one_stays_and_nothing_is_on_trial() {
        let newer: Version = "99.0.0".parse().unwrap();
        type Spoil = fn(&Home, &Path);
        let steps: [(&str, Spoil); 5] = [
            ("its folder", |home, _| {
                fs::write(folder(home), "a file").unwrap();
            }),
            ("a copy of the old one", |home, _| {
                fs::create_dir_all(folder(home).join("previous")).unwrap();
            }),
            ("the trial", |home, _| {
                fs::create_dir_all(folder(home).join(TRIAL)).unwrap();
            }),
            ("reading the new one", |_, program| {
                fs::remove_file(program).unwrap();
                fs::create_dir(program).unwrap();
            }),
            ("writing the new one", |home, _| {
                fs::create_dir_all(home.0.join("mehd.new")).unwrap();
            }),
        ];
        for (step, spoil) in steps {
            let home = home();
            let (own, program) = (home.0.join("mehd"), home.0.join("newer"));
            fs::write(&own, "the old one").unwrap();
            fs::write(&program, "the new one").unwrap();
            spoil(&home, &program);
            install(&home, &own, &program, newer, "its sum").unwrap_err();

            assert_eq!(fs::read_to_string(&own).unwrap(), "the old one", "{step}");
            assert_eq!(Trial::resume(&home), None, "{step}");
            let left = fs::read_dir(folder(&home)).into_iter().flatten();
            let left = left.flatten().map(|entry| entry.path());
            let left = left.into_iter().find(|path| path.is_file());
            assert_eq!(left, None, "{step}");
            assert!(!own.with_extension("new").is_file(), "{step}");
        }
    }

    #[test]
    fn one_that_couldnt_be_put_in_place_rests_a_day_even_if_that_cant_be_saved() {
        let newer: Version = "99.0.0".parse().unwrap();
        for can_save in [true, false] {
            let home = home();
            if !can_save {
                fs::create_dir_all(folder(&home).join("failed.json")).unwrap();
            }
            fs::create_dir_all(folder(&home)).unwrap();
            let mut last = LastFailure::of(&home);
            let full =
                Failed::to_install(newer, Channel::Stable, "its sum", "the disk is full".into());
            last.note(full.clone());
            assert_eq!(last.keeps_back("its sum"), Some(&full));
            assert_eq!(last.keeps_back("another sum"), None);
            let after_a_restart = LastFailure::of(&home);
            let kept = after_a_restart.keeps_back("its sum");
            assert_eq!(kept.is_some(), can_save);
            assert_eq!(after_a_restart.one_to_tell(None), None);

            last.note(Failed {
                at_ms: now_ms() - REST.as_millis() as u64,
                ..full
            });
            assert_eq!(last.keeps_back("its sum"), None, "a day later");
        }
    }

    const HOUR: Duration = Duration::from_secs(60 * 60);
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn keeps(home: &Home, version: &str, name: &str, age: Duration) -> PathBuf {
        let kept = backup_folder(home, version);
        fs::create_dir_all(&kept).unwrap();
        let file = kept.join(name);
        fs::write(&file, version).unwrap();
        let at = SystemTime::now() - age;
        let its = fs::File::options().write(true).open(&file).unwrap();
        its.set_modified(at).unwrap();
        file
    }

    fn all_kept(home: &Home) -> Vec<String> {
        let files = backup_folders(home).flat_map(|kept| fs::read_dir(kept).unwrap());
        let files = files.map(|entry| entry.unwrap().path());
        let within = folder(home);
        let mut names: Vec<_> = files
            .map(|file| file.strip_prefix(&within).unwrap().display().to_string())
            .collect();
        names.sort();
        names
    }

    fn on_trial(home: &Home) -> (PathBuf, Trial) {
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        begin_trial(home, &own, Version::own(), "its sum").unwrap();
        fs::write(&own, "the new one").unwrap();
        (own, Trial::resume(home).unwrap())
    }

    fn database(home: &Home, says: &str) -> (PathBuf, Connection) {
        let path = home.0.join(THREADS);
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE notes (said TEXT)").unwrap();
        db.execute("INSERT INTO notes VALUES (?1)", [says]).unwrap();
        (path, db)
    }

    #[test]
    fn once_an_update_settled_only_the_newest_copy_of_each_database_stays() {
        let home = home();
        for (version, days) in [("0.0.1", 4), ("0.0.2", 3), ("0.0.3", 2)] {
            keeps(&home, version, THREADS, days * DAY);
        }
        for (version, days) in [("0.0.1", 4), ("0.0.2", 3)] {
            keeps(&home, version, GATEWAY, days * DAY);
            keeps(&home, version, SECRETS, days * DAY);
        }
        let before_it = all_kept(&home);
        let (_, trial) = on_trial(&home);
        let own = Version::own().to_string();
        keeps(&home, &own, THREADS, HOUR);
        clean_up(&home);
        assert_eq!(all_kept(&home).len(), before_it.len() + 1, "on trial");

        trial.pass(&home).unwrap();
        let mut newest = [
            "before-0.0.2/gateway.db".to_owned(),
            "before-0.0.2/secrets.json".to_owned(),
            format!("before-{own}/threads.db"),
        ];
        newest.sort();
        assert_eq!(all_kept(&home), newest);
        assert_eq!(backup_folders(&home).count(), 2, "empty folders go too");
        clean_up(&home);
        assert_eq!(all_kept(&home), newest);
    }

    #[test]
    fn stopping_before_older_copies_are_gone_only_delays_that() {
        let home = home();
        for name in [GATEWAY, SECRETS, THREADS] {
            keeps(&home, "0.0.1", name, 3 * DAY);
            keeps(&home, "0.0.2", name, 2 * DAY);
        }
        on_trial(&home);
        fs::remove_file(folder(&home).join(TRIAL)).unwrap();
        fs::remove_file(backup_folder(&home, "0.0.1").join(SECRETS)).unwrap();
        clean_up(&home);
        let newest = ["gateway.db", "secrets.json", "threads.db"];
        assert_eq!(
            all_kept(&home),
            newest.map(|name| format!("before-0.0.2/{name}"))
        );
    }

    #[test]
    fn the_newest_copy_goes_after_a_week_whenever_its_folder_changed() {
        let home = home();
        keeps(&home, "0.0.1", THREADS, 8 * DAY);
        keeps(&home, "0.0.1", SECRETS, 8 * DAY);
        keeps(&home, "0.0.2", GATEWAY, 6 * DAY);
        clean_up(&home);
        assert_eq!(all_kept(&home), ["before-0.0.2/gateway.db"]);
    }

    #[test]
    fn neither_an_empty_copy_nor_one_from_the_future_pushes_out_another() {
        let home = home();
        keeps(&home, "0.0.1", GATEWAY, 2 * DAY);
        keeps(&home, "0.0.1", SECRETS, 2 * DAY);
        fs::write(keeps(&home, "0.0.2", GATEWAY, DAY), "").unwrap();
        keeps(&home, "0.0.2", SECRETS, DAY);
        keeps(&home, "0.0.1", THREADS, 2 * DAY);
        let later = keeps(&home, "0.0.2", THREADS, DAY);
        let its = fs::File::options().write(true).open(later).unwrap();
        its.set_modified(SystemTime::now() + DAY).unwrap();
        let all = all_kept(&home);
        assert_eq!(all.len(), 6);
        clean_up(&home);
        assert_eq!(all_kept(&home), all);
    }

    #[test]
    fn stopping_while_it_copies_leaves_the_last_copy_and_a_way_back() {
        let home = home();
        keeps(&home, "0.0.1", THREADS, DAY);
        let (store, db) = database(&home, "old");
        let (own, _) = on_trial(&home);
        let partial = folder(&home).join(THREADS).with_extension(PARTIAL);
        fs::write(&partial, "half of").unwrap();
        clean_up(&home);
        assert_eq!(all_kept(&home), ["before-0.0.1/threads.db"]);
        drop(db);
        let trial = Trial::resume(&home).unwrap();
        trial.give_up(&home, &own, "crashed").unwrap();
        assert_eq!(says(&store), "old");
        assert!(!partial.exists());
        clean_up(&home);
        assert_eq!(all_kept(&home), ["before-0.0.1/threads.db"]);
    }

    #[test]
    fn a_copy_that_doesnt_fit_isnt_begun_and_leaves_nothing() {
        let home = home();
        let (store, db) = database(&home, "old");
        fs::create_dir_all(folder(&home)).unwrap();
        let partial = folder(&home).join(THREADS).with_extension(PARTIAL);
        fs::write(&partial, "half of").unwrap();
        db.execute_batch("BEGIN").unwrap();
        back_up(&db, &store).unwrap_err();
        assert!(!partial.exists(), "it can't be copied within a transaction");
        db.execute_batch("ROLLBACK").unwrap();
        let has = size_of(&db).unwrap();
        db.execute_batch("INSERT INTO notes VALUES (zeroblob(100000))")
            .unwrap();
        assert!(size_of(&db).unwrap() >= has + 90_000);
        db.execute_batch("DELETE FROM notes WHERE length(said) > 10")
            .unwrap();
        assert_eq!(size_of(&db).unwrap(), has, "what's free isn't copied");
    }

    #[test]
    fn half_a_copy_of_threads_is_gone_after_a_start() {
        let home = home();
        fs::create_dir_all(folder(&home)).unwrap();
        let of_an_update = folder(&home).join(THREADS).with_extension(PARTIAL);
        let of_going_back = home.0.join("threads.new");
        for half in [&of_an_update, &of_going_back] {
            fs::write(half, "half of").unwrap();
        }
        clean_up(&home);
        assert!(!of_an_update.exists() && !of_going_back.exists());
    }

    #[test]
    fn going_back_from_a_second_update_needs_only_its_own_copies() {
        for changes_it in [true, false] {
            let home = home();
            let (store, db) = database(&home, "of the first");
            let own = home.0.join("mehd");
            fs::write(&own, "the one before both").unwrap();
            begin_trial(&home, &own, "0.0.1".parse().unwrap(), "its sum").unwrap();
            let first = keeps(&home, "0.0.1", THREADS, HOUR);
            let (own, _) = on_trial(&home);
            if changes_it {
                back_up(&db, &store).unwrap();
                db.execute_batch("UPDATE notes SET said = 'of the second'")
                    .unwrap();
            }
            drop(db);
            clean_up(&home);
            assert!(first.exists());
            let trial = Trial::resume(&home).unwrap();
            trial.give_up(&home, &own, "crashed").unwrap();
            assert_eq!(says(&store), "of the first");
            assert_eq!(fs::read_to_string(&own).unwrap(), "the old one");
            clean_up(&home);
            assert_eq!(all_kept(&home), ["before-0.0.1/threads.db"]);
        }
    }

    #[test]
    fn another_build_of_a_number_leaves_the_last_copy_until_theres_a_newer_one() {
        let home = home();
        let own = Version::own().to_string();
        keeps(&home, &own, THREADS, DAY);
        keeps(&home, &own, SECRETS, DAY);
        let (store, db) = database(&home, "old");
        let (_, trial) = on_trial(&home);
        assert!(
            !backup_folder(&home, &own).exists(),
            "it isn't what to go back to"
        );
        let kept = all_kept(&home);
        assert_eq!(kept.len(), 1, "keys go right away: {kept:?}");
        trial.pass(&home).unwrap();
        assert_eq!(all_kept(&home), kept, "nothing newer was made");

        let (_, trial) = on_trial(&home);
        back_up(&db, &store).unwrap();
        assert_eq!(all_kept(&home).len(), 2);
        trial.pass(&home).unwrap();
        assert_eq!(all_kept(&home), [format!("before-{own}/threads.db")]);
    }

    #[test]
    fn another_build_of_a_number_keeps_no_database_with_keys() {
        for (rows, stays) in [("", true), ("INSERT INTO secrets VALUES ('it')", false)] {
            let home = home();
            let kept = backup_folder(&home, &Version::own().to_string());
            fs::create_dir_all(&kept).unwrap();
            let db = Connection::open(kept.join(GATEWAY)).unwrap();
            db.execute_batch(&format!("CREATE TABLE secrets (name TEXT); {rows}"))
                .unwrap();
            drop(db);
            on_trial(&home);
            assert_eq!(all_kept(&home).len(), usize::from(stays), "{rows}");
        }
    }

    #[test]
    fn a_copy_made_while_the_clock_was_behind_is_still_the_newest() {
        let home = home();
        let earlier = keeps(&home, "0.0.1", THREADS, Duration::ZERO);
        let dated = |at| {
            let its = fs::File::options().write(true).open(&earlier).unwrap();
            its.set_modified(at).unwrap();
        };
        dated(SystemTime::now() + HOUR);
        let (store, db) = database(&home, "old");
        let (_, trial) = on_trial(&home);
        back_up(&db, &store).unwrap();
        let date = |file: &Path| file.metadata().unwrap().modified().unwrap();
        assert!(date(&kept(&home.0, THREADS)) > date(&earlier));
        trial.pass(&home).unwrap();
        assert_eq!(all_kept(&home).len(), 2, "until the clock is right");

        fs::remove_file(kept(&home.0, THREADS)).unwrap();
        dated(SystemTime::now() + 30 * DAY);
        back_up(&db, &store).unwrap();
        assert!(date(&kept(&home.0, THREADS)) <= SystemTime::now());
    }

    #[test]
    fn a_build_put_there_by_hand_on_trial_leaves_what_to_go_back_to() {
        let home = home();
        let (store, db) = database(&home, "old");
        let gateway = home.0.join(GATEWAY);
        let its = Connection::open(&gateway).unwrap();
        its.execute_batch("CREATE TABLE notes (said TEXT); INSERT INTO notes VALUES ('old')")
            .unwrap();
        let secrets = home.0.join(SECRETS);
        fs::write(&secrets, "keys").unwrap();
        let (own, trial) = on_trial(&home);
        for (db, path) in [(&db, &store), (&its, &gateway)] {
            back_up(db, path).unwrap();
            db.execute_batch("UPDATE notes SET said = 'new'").unwrap();
        }
        fs::remove_file(&secrets).unwrap();
        for (db, path) in [(&db, &store), (&its, &gateway)] {
            back_up(db, path).unwrap();
        }
        drop((db, its));
        trial.give_up(&home, &own, "crashed").unwrap();
        assert_eq!([says(&store), says(&gateway)], ["old", "old"]);
        assert_eq!(fs::read_to_string(&secrets).unwrap(), "keys");
    }

    #[test]
    fn one_that_passed_leaves_the_next_ones_trial_alone() {
        let home = home();
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        let passed = Trial::resume(&home).unwrap();
        passed.pass(&home).unwrap();
        begin_trial(&home, &own, "99.0.0".parse().unwrap(), "its sum").unwrap();
        passed.was_stopped(&home);
        let next: Trial = load(&folder(&home).join(TRIAL)).unwrap();
        assert_eq!((&*next.to, next.starts), ("99.0.0", 0));
    }

    #[test]
    fn what_was_left_of_going_back_never_replaces_what_another_mehd_did_since() {
        for updates_again in [false, true] {
            let home = home();
            let (store, db) = database(&home, "old");
            let (own, trial) = on_trial(&home);
            back_up(&db, &store).unwrap();
            let decided = Trial {
                goes_back: Some("crashed".into()),
                ..trial
            };
            let file = folder(&home).join(TRIAL);
            save(&file, &decided).unwrap();
            let kept = backup_folder(&home, &decided.to);
            fs::hard_link(&file, kept.join(TRIAL)).unwrap();
            fs::rename(&kept, rollback_folder(&home, &decided.to)).unwrap();
            db.execute_batch("UPDATE notes SET said = 'since then'")
                .unwrap();
            drop(db);

            fs::remove_file(&file).unwrap();
            if updates_again {
                begin_trial(&home, &own, Version::own(), "its sum").unwrap();
            }
            finish_rollback(&home).unwrap();
            assert_eq!(says(&store), "since then");
            let resumed = Trial::resume(&home);
            assert_eq!(resumed.is_some(), updates_again);
            assert_eq!(resumed.and_then(|trial| trial.is_hopeless()), None);
            let left: Vec<_> = backup_folders(&home).collect();
            assert_eq!(left.len(), 1);
            assert_eq!(says(&left[0].join(THREADS)), "old");
            assert!(!left[0].join(TRIAL).exists());
        }
    }

    #[test]
    fn going_back_can_be_done_again_until_its_trial_is_over() {
        let home = home();
        let (store, db) = database(&home, "old");
        let (own, trial) = on_trial(&home);
        back_up(&db, &store).unwrap();
        db.execute_batch("UPDATE notes SET said = 'new'").unwrap();
        drop(db);
        let file = folder(&home).join(TRIAL);
        trial.give_up(&home, &own, "crashed").unwrap();
        save(&file, &trial).unwrap();
        trial.give_up(&home, &own, "crashed").unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "the old one");
        assert!(!own.with_extension("new").exists());
        assert_eq!(says(&store), "old");
        assert_eq!(Trial::resume(&home), None);
        assert_eq!(backup_folders(&home).count(), 0);
    }

    #[test]
    fn stopping_it_yourself_isnt_held_against_it() {
        let home = home();
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        for _ in 0..STARTS * 2 {
            let trial = Trial::resume(&home).unwrap();
            assert_eq!(trial.is_hopeless(), None);
            trial.was_stopped(&home);
        }
    }

    #[test]
    fn one_that_keeps_stopping_is_noticed_and_one_that_works_isnt() {
        let home = home();
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        for _ in 0..STARTS {
            assert_eq!(Trial::resume(&home).unwrap().is_hopeless(), None);
        }
        assert!(Trial::resume(&home).unwrap().is_hopeless().is_some());
        let works = Trial::resume(&home).unwrap();
        works.pass(&home).unwrap();
        works.was_stopped(&home);
        assert_eq!(Trial::resume(&home), None);

        begin_trial(&home, &own, "99.0.0".parse().unwrap(), "its sum").unwrap();
        assert_eq!(Trial::resume(&home), None);
    }
}
