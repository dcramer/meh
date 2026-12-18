use crate::{home::Home, moving, now_ms};
use meh_link::release::Version;
use rusqlite::Connection;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const REACHES_WITHIN: Duration = Duration::from_secs(5 * 60);
pub const STAYS_UP: Duration = Duration::from_secs(10);
const STARTS: u32 = 3;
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
}

impl Failed {
    fn is_recent(&self) -> bool {
        now_ms().saturating_sub(self.at_ms) < REST.as_millis() as u64
    }
}

fn folder(home: &Home) -> PathBuf {
    home.0.join("updates")
}

fn load<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn save(file: &Path, what: &impl Serialize) -> io::Result<()> {
    std::fs::write(file, serde_json::to_vec(what)?)
}

pub fn begin(home: &Home, own: &Path, to: Version, sent: Option<&str>) -> io::Result<()> {
    let folder = folder(home);
    std::fs::create_dir_all(&folder)?;
    match std::fs::remove_dir_all(before(home, &to.to_string())) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::copy(own, folder.join("previous"))?;
    let agents = std::fs::read_dir(home.0.join("agents"));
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
    };
    save(&folder.join("trial.json"), &trial)
}

pub fn agents(home: &Path) -> BTreeSet<String> {
    let trial: Option<Trial> = load(&home.join("updates/trial.json"));
    trial.map(|trial| trial.agents).unwrap_or_default()
}

pub fn failed(home: &Home, version: Version) -> Option<Failed> {
    let failed: Failed = load(&folder(home).join("failed.json"))?;
    (failed.version == version.to_string() && failed.is_recent()).then_some(failed)
}

pub fn sent_one_failed(home: &Home) -> Option<Failed> {
    let failed: Option<Failed> = load(&folder(home).join("failed.json"));
    let is_past = |version: &str| version.parse().is_ok_and(|it: Version| it < Version::own());
    failed.filter(|failed| failed.was_sent && failed.is_recent() && !is_past(&failed.version))
}

fn before(home: &Home, version: &str) -> PathBuf {
    folder(home).join(format!("before-{version}"))
}

impl Trial {
    pub fn resume(home: &Home) -> Option<Self> {
        let file = folder(home).join("trial.json");
        let mut trial: Self = load(&file)?;
        if trial.to != Version::own().to_string() {
            let _ = std::fs::remove_file(file);
            return None;
        }
        trial.starts += 1;
        let _ = save(&file, &trial);
        Some(trial)
    }

    pub fn is_hopeless(&self) -> Option<String> {
        (self.starts > STARTS).then(|| format!("stopped {STARTS} times"))
    }

    pub fn was_stopped(&self, home: &Home) {
        let file = folder(home).join("trial.json");
        if file.exists() {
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
        let _ = std::fs::remove_file(folder(home).join("trial.json"));
        let _ = std::fs::remove_file(folder(home).join("failed.json"));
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
        };
        save(&folder.join("failed.json"), &failed)?;
        restore(home, &self.to)?;
        replace(&folder.join("previous"), own)?;
        std::fs::remove_file(folder.join("trial.json"))
    }
}

pub fn replace(new: &Path, own: &Path) -> io::Result<()> {
    let beside = own.with_extension("new");
    std::fs::copy(new, &beside)?;
    std::fs::rename(&beside, own)
}

pub fn back_up(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    let (Some(home), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let folder = home.join(format!("updates/before-{}", Version::own()));
    let partial = home.join("updates").join(name).with_extension("partial");
    let cannot = |error: io::Error| rusqlite::Error::ToSqlConversionFailure(error.into());
    std::fs::create_dir_all(&folder).map_err(cannot)?;
    let _ = std::fs::remove_file(&partial);
    db.execute("VACUUM INTO ?1", [partial.to_string_lossy()])?;
    std::fs::File::options()
        .write(true)
        .open(&partial)
        .and_then(|file| file.sync_all())
        .and_then(|()| std::fs::rename(&partial, folder.join(name)))
        .map_err(cannot)?;
    tracing::info!("kept {} as it was", name.to_string_lossy());
    Ok(())
}

fn restore(home: &Home, version: &str) -> io::Result<()> {
    let Ok(kept) = std::fs::read_dir(before(home, version)) else {
        return Ok(());
    };
    for store in kept {
        let store = store?;
        let own = home.0.join(store.file_name());
        for more in ["-wal", "-shm"] {
            let mut beside = own.clone().into_os_string();
            beside.push(more);
            let _ = std::fs::remove_file(beside);
        }
        replace(&store.path(), &own)?;
    }
    Ok(())
}

pub fn forget_store(home: &Home, name: &str) {
    let kept = std::fs::read_dir(folder(home)).into_iter().flatten();
    for entry in kept.flatten() {
        if entry.file_name().to_string_lossy().starts_with("before-") {
            moving::remove(&entry.path().join(name));
        }
    }
}

pub fn tidy(home: &Home) {
    let kept = std::fs::read_dir(folder(home)).into_iter().flatten();
    for entry in kept.flatten() {
        let old = entry
            .metadata()
            .and_then(|about| about.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > BACKUP));
        if old && entry.file_name().to_string_lossy().starts_with("before-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn kept(home: &Path, name: &str) -> PathBuf {
        before(&Home(home.to_owned()), &Version::own().to_string()).join(name)
    }

    fn home() -> Home {
        let name = format!("meh-trial-{:x}", rand::random::<u64>());
        let home = Home(std::env::temp_dir().join(name));
        std::fs::create_dir_all(&home.0).unwrap();
        home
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
        std::fs::create_dir_all(&kept).unwrap();
        for name in ["gateway.db", "threads.db"] {
            std::fs::write(kept.join(name), "kept").unwrap();
        }
        moving::forget(&home, true);
        assert!(kept.join("gateway.db").exists());
        moving::forget(&home, false);
        assert!(!kept.join("gateway.db").exists());
        assert!(kept.join("threads.db").exists());
        std::fs::remove_dir_all(home.0).unwrap();
    }

    #[test]
    fn one_that_doesnt_work_makes_way_with_the_stores_as_they_were() {
        let home = home();
        let (own, store) = (home.0.join("mehd"), home.0.join("threads.db"));
        std::fs::write(&own, "the old one").unwrap();
        std::fs::create_dir_all(home.0.join("agents/codex-1")).unwrap();
        begin(&home, &own, Version::own(), None).unwrap();
        assert_eq!(agents(&home.0), ["codex-1".to_owned()].into());
        std::fs::write(&own, "the new one").unwrap();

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

        assert_eq!(std::fs::read_to_string(&own).unwrap(), "the old one");
        assert_eq!(says(&store), "old");
        let failed = failed(&home, Version::own()).unwrap();
        assert_eq!(failed.did.as_deref(), Some("can't reach the gateway"));
        assert_eq!(
            failed.why, "it can't reach the gateway",
            "for an older mehd"
        );
        assert_eq!(
            super::failed(&home, "99.0.0".parse().unwrap()),
            None,
            "a newer one isn't held back"
        );
        assert_eq!(Trial::resume(&home), None);
        std::fs::remove_dir_all(home.0).unwrap();
    }

    #[test]
    fn going_back_never_restores_what_an_earlier_build_of_that_number_kept() {
        let home = home();
        let (own, store) = (home.0.join("mehd"), home.0.join("threads.db"));
        std::fs::write(&own, "the old one").unwrap();
        let kept = before(&home, &Version::own().to_string());
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("threads.db"), "from last week").unwrap();
        std::fs::write(&store, "from today").unwrap();

        begin(&home, &own, Version::own(), Some("its sum")).unwrap();
        let trial = Trial::resume(&home).unwrap();
        trial.give_up(&home, &own, "crashed").unwrap();
        assert_eq!(std::fs::read_to_string(&store).unwrap(), "from today");
        let failed = sent_one_failed(&home).unwrap();
        assert_eq!(failed.did.as_deref(), Some("crashed"));
        assert_eq!(failed.sum, "its sum");
        std::fs::remove_dir_all(home.0).unwrap();
    }

    #[test]
    fn stopping_it_yourself_isnt_held_against_it() {
        let home = home();
        let own = home.0.join("mehd");
        std::fs::write(&own, "the old one").unwrap();
        begin(&home, &own, Version::own(), None).unwrap();
        for _ in 0..STARTS * 2 {
            let trial = Trial::resume(&home).unwrap();
            assert_eq!(trial.is_hopeless(), None);
            trial.was_stopped(&home);
        }
        std::fs::remove_dir_all(home.0).unwrap();
    }

    #[test]
    fn one_that_keeps_stopping_is_noticed_and_one_that_works_isnt() {
        let home = home();
        let own = home.0.join("mehd");
        std::fs::write(&own, "the old one").unwrap();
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
        std::fs::remove_dir_all(home.0).unwrap();
    }
}
