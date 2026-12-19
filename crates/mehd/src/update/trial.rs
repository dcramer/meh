use crate::{
    gateway::has_secrets, home::Home, log_error, moving, now_ms, private, spare::has_room,
};
pub use meh_link::release::STAYS_UP;
use meh_link::{api::NewVersion, release::Version};
use rusqlite::Connection;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const REACHES_WITHIN: Duration = Duration::from_secs(5 * 60);
const STARTS: u32 = 3;
const GATEWAY: &str = "gateway.db";
const SECRETS: &str = "secrets.json";
const PARTIAL: &str = "partial";
const TO_FORGET: &str = "forget-the-gateway";
const DOWNLOADED: &str = "mehd-";
const REST: Duration = Duration::from_secs(24 * 60 * 60);
const BACKUP: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    from: String,
    to: String,
    starts: u32,
    agents: BTreeSet<String>,
    #[serde(default)]
    was_sent: bool,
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
    was_sent: bool,
    #[serde(default)]
    pub sum: String,
    #[serde(default)]
    never_ran: bool,
}

impl Failed {
    pub fn to_install(version: Version, sent: Option<&str>, why: String) -> Self {
        Self {
            version: version.to_string(),
            why,
            did: None,
            at_ms: now_ms(),
            was_sent: sent.is_some(),
            sum: sent.unwrap_or_default().to_owned(),
            never_ran: true,
        }
    }

    fn again_ms(&self) -> u64 {
        self.at_ms + REST.as_millis() as u64
    }

    fn is_recent(&self) -> bool {
        now_ms() < self.again_ms()
    }

    pub fn told(self) -> NewVersion {
        let again_ms = self.never_ran.then(|| self.again_ms());
        NewVersion {
            problem: Some(match self.never_ran {
                true => format!("Update failed: {}", self.why),
                false => format!("It went back, because {}", self.why),
            }),
            version: self.version,
            was_sent: self.was_sent,
            sum: self.sum,
            rolled_back: self.did,
            failed_ms: Some(self.at_ms),
            again_ms,
            ..NewVersion::default()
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

    pub fn note(&mut self, failed: Failed) {
        if let Err(error) = save(&self.file, &failed) {
            meh_telemetry::report!(error, "couldn't save why an update failed");
        }
        self.failed = Some(failed);
    }

    fn recent(&self) -> Option<&Failed> {
        self.failed.as_ref().filter(|failed| failed.is_recent())
    }

    pub fn keeps_back(&self, version: Version, sent: Option<&str>) -> Option<&Failed> {
        self.recent().filter(|failed| match sent {
            Some(sum) => failed.sum == sum,
            None => failed.version == version.to_string(),
        })
    }

    pub fn sent_one_that_went_back(&self) -> Option<&Failed> {
        let is_past = |version: &str| version.parse().is_ok_and(|it: Version| it < Version::own());
        self.recent()
            .filter(|failed| failed.was_sent && !failed.never_ran && !is_past(&failed.version))
    }
}

fn folder(home: &Home) -> PathBuf {
    home.0.join("updates")
}

pub fn downloaded(home: &Home, version: Version) -> PathBuf {
    folder(home).join(format!("{DOWNLOADED}{version}"))
}

fn load<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn save(file: &Path, what: &impl Serialize) -> io::Result<()> {
    let text = serde_json::to_vec(what)?;
    whole(file, |beside| fs::write(beside, &text))
}

fn whole(file: &Path, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let beside = file.with_extension("new");
    let written = write(&beside)
        .and_then(|()| fs::File::open(&beside)?.sync_all())
        .and_then(|()| fs::rename(&beside, file));
    if let Err(error) = &written {
        tracing::warn!("exception.message" = %error, file = %file.display(), "couldn't write a file");
        let _ = fs::remove_file(&beside);
    }
    written
}

pub fn put_in_place(
    home: &Home,
    own: &Path,
    program: &Path,
    to: Version,
    sent: Option<&str>,
) -> io::Result<()> {
    let both = own.metadata()?.len() + program.metadata()?.len();
    for place in [&home.0, own.parent().unwrap_or(own)] {
        has_room(place, both)?;
    }
    let placed = begin(home, own, to, sent).and_then(|()| replace(program, own));
    if placed.is_err() {
        for file in ["trial.json", "previous"] {
            let _ = fs::remove_file(folder(home).join(file));
        }
    }
    placed
}

pub fn begin(home: &Home, own: &Path, to: Version, sent: Option<&str>) -> io::Result<()> {
    let folder = folder(home);
    fs::create_dir_all(&folder)?;
    match fs::remove_dir_all(before(home, &to.to_string())) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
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
        was_sent: sent.is_some(),
        sum: sent.unwrap_or_default().to_owned(),
        goes_back: None,
    };
    save(&folder.join("trial.json"), &trial)
}

pub fn is_on(home: &Home) -> bool {
    let trial: Option<Trial> = load(&folder(home).join("trial.json"));
    trial.is_some_and(|trial| trial.to == Version::own().to_string())
}

pub fn agents(home: &Path) -> BTreeSet<String> {
    let trial: Option<Trial> = load(&home.join("updates/trial.json"));
    trial.map(|trial| trial.agents).unwrap_or_default()
}

fn before(home: &Home, version: &str) -> PathBuf {
    folder(home).join(format!("before-{version}"))
}

impl Trial {
    pub fn resume(home: &Home) -> Option<Self> {
        let file = folder(home).join("trial.json");
        let mut trial: Self = load(&file)?;
        if trial.to != Version::own().to_string() {
            let _ = fs::remove_file(file);
            return None;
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
        let file = folder(home).join("trial.json");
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

    pub fn pass(&self, home: &Home) {
        tracing::info!("{} works, so {} isn't needed", self.to, self.from);
        let _ = fs::remove_file(folder(home).join("trial.json"));
        let _ = fs::remove_file(folder(home).join("failed.json"));
        forget_what_waited(home);
    }

    pub fn give_up(&self, home: &Home, own: &Path, did: &str) -> io::Result<()> {
        let folder = folder(home);
        let failed = Failed {
            version: self.to.clone(),
            why: format!("it {did}"),
            did: Some(did.to_owned()),
            at_ms: now_ms(),
            was_sent: self.was_sent,
            sum: self.sum.clone(),
            never_ran: false,
        };
        LastFailure::of(home).note(failed);
        let going_back = Self {
            goes_back: Some(did.to_owned()),
            ..self.clone()
        };
        let _ = save(&folder.join("trial.json"), &going_back);
        restore(home, &self.to)?;
        replace(&folder.join("previous"), own)?;
        forget_gateway(home);
        forget_half_made(home);
        fs::remove_file(folder.join("trial.json"))
    }
}

pub fn replace(new: &Path, own: &Path) -> io::Result<()> {
    whole(own, |beside| fs::copy(new, beside).map(drop))
}

pub fn put_secrets_aside(home: &Path) -> io::Result<()> {
    let own = home.join(SECRETS);
    if !own.exists() {
        return Ok(());
    }
    let folder = before(&Home(home.to_owned()), &Version::own().to_string());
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

pub fn back_up(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    let (Some(home), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let updates = home.join("updates");
    let folder = updates.join(format!("before-{}", Version::own()));
    let cannot = |error: io::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    fs::create_dir_all(&folder).map_err(cannot)?;
    let partial = updates.join(name).with_extension(PARTIAL);
    private::make_empty(&partial).map_err(cannot)?;
    db.execute("VACUUM INTO ?1", [partial.to_string_lossy()])?;
    put_whole(&partial, &folder.join(name)).map_err(cannot)?;
    if name == GATEWAY {
        back_up_secrets(home, &folder).map_err(cannot)?;
    }
    tracing::info!("kept {} as it was", name.to_string_lossy());
    Ok(())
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
    put_whole(&partial, &kept)
}

fn put_whole(partial: &Path, whole: &Path) -> io::Result<()> {
    private::bring_to_disk(partial)?;
    fs::rename(partial, whole)?;
    private::bring_folder_to_disk(whole)
}

fn restore(home: &Home, version: &str) -> io::Result<()> {
    let mut kept = match fs::read_dir(before(home, version)) {
        Ok(kept) => kept.collect::<io::Result<Vec<_>>>()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    kept.sort_by_key(|store| store.file_name() != SECRETS);
    let both = |store: &fs::DirEntry| {
        let own = home.0.join(store.file_name());
        (own.with_extension("new"), own)
    };
    let copy = |store: &fs::DirEntry| {
        let (new, _) = both(store);
        private::make_empty(&new)?;
        fs::write(&new, fs::read(store.path())?)?;
        private::bring_to_disk(&new)
    };
    if let Err(error) = kept.iter().try_for_each(copy) {
        for store in &kept {
            let _ = private::remove(&both(store).0);
        }
        return Err(error);
    }
    for store in &kept {
        let (new, own) = both(store);
        private::beside(&own).try_for_each(|file| private::remove(&file))?;
        fs::rename(new, &own)?;
        private::bring_folder_to_disk(&own)?;
    }
    Ok(())
}

fn each_before(home: &Home) -> impl Iterator<Item = PathBuf> {
    let kept = fs::read_dir(folder(home)).into_iter().flatten().flatten();
    let kept = kept.filter(|it| it.file_name().to_string_lossy().starts_with("before-"));
    kept.map(|it| it.path())
}

pub fn forget_gateway(home: &Home) {
    for kept in each_before(home) {
        moving::remove(&kept.join(GATEWAY));
        moving::remove(&kept.join(SECRETS));
    }
    moving::remove(&folder(home).join(TO_FORGET));
}

pub fn forget_gateway_once_it_works(home: &Home) {
    if !is_on(home) {
        return forget_gateway(home);
    }
    let waits = fs::write(folder(home).join(TO_FORGET), "");
    log_error("couldn't save what to forget after an update", waits);
    if !is_on(home) {
        forget_what_waited(home);
    }
}

fn forget_what_waited(home: &Home) {
    if folder(home).join(TO_FORGET).exists() {
        forget_gateway(home);
    }
}

pub fn forget_gateway_with_secrets(home: &Home) {
    for kept in each_before(home) {
        moving::remove(&kept.join(SECRETS));
        let database = kept.join(GATEWAY);
        if has_secrets(&database) {
            moving::remove(&database);
        }
    }
}

pub fn forget_half_made(home: &Home) {
    for name in [GATEWAY, SECRETS] {
        moving::remove(&folder(home).join(name).with_extension(PARTIAL));
    }
}

pub fn tidy(home: &Home) {
    let kept = fs::read_dir(folder(home)).into_iter().flatten();
    for entry in kept.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(DOWNLOADED) {
            let _ = fs::remove_file(entry.path());
        }
    }
    forget_old(home);
}

pub async fn keep_only_a_week(home: Home) {
    loop {
        tokio::time::sleep(REST).await;
        let its = home.clone();
        let _ = meh_telemetry::blocking(move || forget_old(&its)).await;
    }
}

fn forget_old(home: &Home) {
    let needed = is_on(home).then(|| before(home, &Version::own().to_string()));
    if needed.is_none() {
        forget_what_waited(home);
    }
    for kept in each_before(home).filter(|kept| Some(kept) != needed.as_ref()) {
        let is_old = kept
            .metadata()
            .and_then(|about| about.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > BACKUP));
        if is_old {
            let _ = fs::remove_dir_all(kept);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn kept(home: &Path, name: &str) -> PathBuf {
        before(&Home(home.to_owned()), &Version::own().to_string()).join(name)
    }

    fn home() -> meh_testing::Within<Home> {
        meh_testing::Folder::new().holds(Home)
    }

    fn says(db: &Path) -> String {
        let db = Connection::open(db).unwrap();
        db.query_row("SELECT said FROM notes", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn what_a_gateway_kept_before_an_update_is_forgotten_with_the_rest() {
        let home = home();
        let kept = before(&home, "0.1.0");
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
        moving::forget(&home, true);
        assert_eq!(left(), (true, false), "it has settings and no secrets");
        keeps(with_secrets);
        moving::forget(&home, true);
        assert_eq!(left(), (false, false));
        for keeps_one in ["CREATE TABLE changes (slot TEXT)", with_secrets] {
            keeps(keeps_one);
            moving::forget(&home, false);
            assert_eq!(left(), (false, false));
        }
    }

    #[test]
    fn one_that_doesnt_work_makes_way_with_the_stores_as_they_were() {
        let home = home();
        let (own, store) = (home.0.join("mehd"), home.0.join("threads.db"));
        fs::write(&own, "the old one").unwrap();
        fs::create_dir_all(home.0.join("agents/codex-1")).unwrap();
        begin(&home, &own, Version::own(), None).unwrap();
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
        let failed = last.keeps_back(Version::own(), None).unwrap();
        assert_eq!(failed.did.as_deref(), Some("can't reach the gateway"));
        assert_eq!(
            failed.why, "it can't reach the gateway",
            "for an older mehd"
        );
        assert_eq!(
            last.keeps_back("99.0.0".parse().unwrap(), None),
            None,
            "a newer one isn't held back"
        );
        assert_eq!(Trial::resume(&home), None);
    }

    #[test]
    fn going_back_never_restores_what_an_earlier_build_of_that_number_kept() {
        let home = home();
        let (own, store) = (home.0.join("mehd"), home.0.join("threads.db"));
        fs::write(&own, "the old one").unwrap();
        let kept = before(&home, &Version::own().to_string());
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join("threads.db"), "from last week").unwrap();
        fs::write(&store, "from today").unwrap();

        begin(&home, &own, Version::own(), Some("its sum")).unwrap();
        let trial = Trial::resume(&home).unwrap();
        trial.give_up(&home, &own, "crashed").unwrap();
        assert_eq!(fs::read_to_string(&store).unwrap(), "from today");
        let last = LastFailure::of(&home);
        let failed = last.sent_one_that_went_back().unwrap();
        assert_eq!(failed.did.as_deref(), Some("crashed"));
        assert_eq!(failed.sum, "its sum");
    }

    #[test]
    fn whichever_step_fails_the_old_one_stays_and_nothing_is_on_trial() {
        let newer: Version = "99.0.0".parse().unwrap();
        type Spoil = fn(&Home, &Path);
        let steps: [(&str, Spoil); 6] = [
            ("its folder", |home, _| {
                fs::write(folder(home), "a file").unwrap();
            }),
            ("what was kept before", |home, _| {
                fs::create_dir_all(folder(home)).unwrap();
                fs::write(before(home, "99.0.0"), "a file").unwrap();
            }),
            ("a copy of the old one", |home, _| {
                fs::create_dir_all(folder(home).join("previous")).unwrap();
            }),
            ("the trial", |home, _| {
                fs::create_dir_all(folder(home).join("trial.json")).unwrap();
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
            put_in_place(&home, &own, &program, newer, None).unwrap_err();

            assert_eq!(fs::read_to_string(&own).unwrap(), "the old one", "{step}");
            assert_eq!(Trial::resume(&home), None, "{step}");
            let left = fs::read_dir(folder(&home)).into_iter().flatten();
            let is_a_file = |path: &PathBuf| path.is_file() && *path != before(&home, "99.0.0");
            let left = left.flatten().map(|entry| entry.path()).find(is_a_file);
            assert_eq!(left, None, "{step}");
            assert!(!own.with_extension("new").is_file(), "{step}");
        }
    }

    #[test]
    fn one_that_couldnt_be_put_in_place_rests_a_day_even_if_that_cant_be_saved() {
        let newer: Version = "99.0.0".parse().unwrap();
        for sent in [None, Some("its sum")] {
            for can_save in [true, false] {
                let home = home();
                if !can_save {
                    fs::create_dir_all(folder(&home).join("failed.json")).unwrap();
                }
                fs::create_dir_all(folder(&home)).unwrap();
                let mut last = LastFailure::of(&home);
                let full = Failed::to_install(newer, sent, "the disk is full".into());
                last.note(full.clone());
                assert_eq!(last.keeps_back(newer, sent), Some(&full));
                assert_eq!(last.keeps_back(newer, Some("another sum")), None);
                let after_a_restart = LastFailure::of(&home);
                let kept = after_a_restart.keeps_back(newer, sent);
                assert_eq!(kept.is_some(), can_save);
                assert_eq!(after_a_restart.sent_one_that_went_back(), None);

                last.note(Failed {
                    at_ms: now_ms() - REST.as_millis() as u64,
                    ..full
                });
                assert_eq!(last.keeps_back(newer, sent), None, "a day later");
            }
        }
    }

    #[test]
    fn a_start_clears_downloads_that_were_cut_off_and_keeps_the_rest() {
        let home = home();
        let kept = before(&home, "0.1.0");
        fs::create_dir_all(&kept).unwrap();
        let cut_off = downloaded(&home, "99.0.0".parse().unwrap());
        for file in [&cut_off, &folder(&home).join("previous")] {
            fs::write(file, "mehd").unwrap();
        }
        tidy(&home);
        assert!(!cut_off.exists());
        assert!(kept.exists() && folder(&home).join("previous").exists());
    }

    #[test]
    fn one_that_passed_leaves_the_next_ones_trial_alone() {
        let home = home();
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        begin(&home, &own, Version::own(), None).unwrap();
        let passed = Trial::resume(&home).unwrap();
        passed.pass(&home);
        begin(&home, &own, "99.0.0".parse().unwrap(), None).unwrap();
        passed.was_stopped(&home);
        let next: Trial = load(&folder(&home).join("trial.json")).unwrap();
        assert_eq!((&*next.to, next.starts), ("99.0.0", 0));
    }

    #[test]
    fn stopping_it_yourself_isnt_held_against_it() {
        let home = home();
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        begin(&home, &own, Version::own(), None).unwrap();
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
        begin(&home, &own, Version::own(), None).unwrap();
        for _ in 0..STARTS {
            assert_eq!(Trial::resume(&home).unwrap().is_hopeless(), None);
        }
        assert!(Trial::resume(&home).unwrap().is_hopeless().is_some());
        let works = Trial::resume(&home).unwrap();
        works.pass(&home);
        works.was_stopped(&home);
        assert_eq!(Trial::resume(&home), None);

        begin(&home, &own, "99.0.0".parse().unwrap(), None).unwrap();
        assert_eq!(Trial::resume(&home), None);
    }
}
