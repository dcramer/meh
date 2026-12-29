use super::InstallError;
use meh_daemon_common::private::{
    bring_all_to_disk, bring_folder_to_disk, remove_if_there, replaces,
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{OwnedMutexGuard, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

const PARTIAL: &str = ".partial-";

pub struct Turns<K> {
    any: Arc<RwLock<()>>,
    each: Mutex<BTreeMap<K, Arc<tokio::sync::Mutex<()>>>>,
}

pub type AsLongAsItComes = OwnedRwLockReadGuard<()>;
pub type NothingComes = OwnedRwLockWriteGuard<()>;

impl<K> Default for Turns<K> {
    fn default() -> Self {
        Self {
            any: Arc::default(),
            each: Mutex::default(),
        }
    }
}

impl<K: Clone + Ord> Turns<K> {
    pub fn expects(&self, which: K) -> bool {
        let mut each = self.each.lock().unwrap();
        let before = each.len();
        each.entry(which).or_default();
        each.len() != before
    }

    pub fn known(&self) -> Vec<K> {
        self.each.lock().unwrap().keys().cloned().collect()
    }

    pub async fn one(&self, which: K) -> (OwnedMutexGuard<()>, AsLongAsItComes) {
        let any = self.any().await;
        let its = self.each.lock().unwrap().entry(which).or_default().clone();
        (its.lock_owned().await, any)
    }

    pub async fn any(&self) -> AsLongAsItComes {
        self.any.clone().read_owned().await
    }

    pub fn forgets(&self, _: &NothingComes) {
        self.each.lock().unwrap().clear();
    }

    pub fn nobodys(&self) -> Option<NothingComes> {
        self.any.clone().try_write_owned().ok()
    }
}

#[derive(Default)]
pub struct InUse(Mutex<BTreeMap<PathBuf, Weak<()>>>);

impl InUse {
    pub fn holds(&self, folder: &Path) -> Arc<()> {
        let mut all = self.0.lock().unwrap();
        all.retain(|_, held| held.strong_count() > 0);
        let held = all.get(folder).and_then(Weak::upgrade).unwrap_or_default();
        all.insert(folder.to_owned(), Arc::downgrade(&held));
        held
    }

    pub fn removes(&self, folder: &Path) -> io::Result<()> {
        let all = self.0.lock().unwrap();
        if all.get(folder).is_some_and(|its| its.strong_count() > 0) {
            return Ok(());
        }
        match fs::symlink_metadata(folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
            Ok(its) if its.is_file() => return Ok(()),
            Ok(_) => {}
        }
        if is_coming(folder) {
            drop(all);
            return fs::remove_dir_all(folder);
        }
        let goes = beside(folder);
        remove_if_there(&goes)?;
        fs::rename(folder, &goes)?;
        drop(all);
        bring_folder_to_disk(&goes)?;
        fs::remove_dir_all(goes)
    }
}

pub fn is_coming(folder: &Path) -> bool {
    let name = folder.file_name().unwrap_or_default();
    name.to_string_lossy().starts_with(PARTIAL)
}

fn beside(folder: &Path) -> PathBuf {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    folder.with_file_name(format!("{PARTIAL}{name}"))
}

pub async fn comes_whole(
    folder: &Path,
    fill: impl AsyncFnOnce(&Path) -> Result<(), InstallError>,
) -> Result<(), InstallError> {
    let coming = beside(folder);
    match tokio::fs::remove_dir_all(&coming).await {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    tokio::fs::create_dir_all(&coming).await?;
    let filled = async {
        fill(&coming).await?;
        let (coming, folder) = (coming.clone(), folder.to_owned());
        let moved = meh_telemetry::blocking(move || {
            bring_all_to_disk(&coming)?;
            replaces(&coming, &folder)
        });
        Ok(moved.await.map_err(io::Error::other)??)
    };
    let filled = filled.await;
    if filled.is_err() {
        let _ = tokio::fs::remove_dir_all(&coming).await;
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::agent_releases::ReleaseError;
    use std::{os::unix::fs::PermissionsExt, task::Poll};

    #[tokio::test]
    async fn a_folder_is_there_whole_or_as_it_was() {
        let all = meh_testing::TestDir::new();
        let its = all.join("acme-1.0.0");
        let names = || {
            let entries = fs::read_dir(&all).unwrap();
            let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
            names.collect::<Vec<_>>()
        };
        let writes = async |text: &'static str, then: Result<(), InstallError>| {
            let written = comes_whole(&its, async |folder| {
                assert_eq!(fs::read_dir(folder)?.count(), 0, "it begins empty");
                fs::write(folder.join("program"), text)?;
                then
            });
            written.await
        };
        let left_by_a_crash = all.join(".partial-acme-1.0.0");
        fs::create_dir(&left_by_a_crash).unwrap();
        fs::write(left_by_a_crash.join("half"), "").unwrap();
        writes("one", Ok(())).await.unwrap();
        writes("two", Err(ReleaseError::Unreadable.into()))
            .await
            .unwrap_err();
        assert_eq!(fs::read(its.join("program")).unwrap(), b"one");
        assert_eq!(names(), ["acme-1.0.0"]);
        writes("three", Ok(())).await.unwrap();
        assert_eq!(fs::read(its.join("program")).unwrap(), b"three");
        assert_eq!(names(), ["acme-1.0.0"]);

        let another = all.join("partial-acme-1.0.0");
        fs::create_dir(&another).unwrap();
        writes("four", Ok(())).await.unwrap();
        assert!(another.exists(), "a command may be called that");

        let stuck = left_by_a_crash.join("stuck");
        fs::create_dir_all(&stuck).unwrap();
        fs::write(stuck.join("half"), "").unwrap();
        let may = |mode| fs::set_permissions(&stuck, fs::Permissions::from_mode(mode)).unwrap();
        may(0o500);
        writes("five", Ok(())).await.unwrap_err();
        may(0o700);
        assert_eq!(fs::read(its.join("program")).unwrap(), b"four");
    }

    #[test]
    fn a_folder_that_went_with_its_command_meanwhile_is_no_error() {
        let all = meh_testing::TestDir::new();
        let in_use = InUse::default();
        let its = all.join("run");
        fs::create_dir(&its).unwrap();
        let held = in_use.holds(&its);
        fs::remove_dir(&its).unwrap();
        in_use.removes(&its).unwrap();
        drop(held);
        in_use.removes(&its).unwrap();
    }

    #[test]
    fn a_file_beside_the_folders_stays() {
        let all = meh_testing::TestDir::new();
        let files = ["notes", ".partial-notes"].map(|name| all.join(name));
        for file in &files {
            fs::write(file, "").unwrap();
        }
        for file in &files {
            InUse::default().removes(file).unwrap();
        }
        assert!(files.iter().all(|file| file.exists()));
    }

    #[test]
    fn whoever_got_hold_of_a_folder_still_has_it_while_others_go() {
        let all = meh_testing::TestDir::new();
        let in_use = InUse::default();
        for _ in 0..100 {
            let its = all.join("acme-1.0.0");
            fs::create_dir(&its).unwrap();
            fs::write(its.join("program"), "").unwrap();
            let is_kept = std::thread::scope(|threads| {
                let runs = threads.spawn(|| {
                    let held = in_use.holds(&its);
                    its.join("program").is_file().then_some(held)
                });
                threads.spawn(|| in_use.removes(&its).unwrap());
                let held = runs.join().unwrap();
                assert!(held.is_none() || its.join("program").is_file());
                held
            });
            assert_eq!(its.exists(), is_kept.is_some());
            drop(is_kept);
            let _ = in_use.removes(&its);
            assert_eq!(fs::read_dir(&all).unwrap().count(), 0);
        }
        let somebodys = all.join("notes");
        fs::write(&somebodys, "mine").unwrap();
        in_use.removes(&somebodys).unwrap();
        assert!(somebodys.exists());
    }

    #[tokio::test]
    async fn nothing_goes_while_something_comes() {
        let turns = Turns::default();
        let one = turns.one("acme").await;
        assert!(turns.nobodys().is_none());
        let another = turns.one("other").await;
        drop(one);
        assert!(turns.nobodys().is_none());
        drop(another);
        let nothing_comes = turns.nobodys().unwrap();
        turns.forgets(&nothing_comes);
        assert_eq!(turns.known(), Vec::<&str>::new());
        drop(nothing_comes);

        let first = turns.one("acme").await;
        let mut second = std::pin::pin!(turns.one("acme"));
        let waits = std::future::poll_fn(|cx| Poll::Ready(second.as_mut().poll(cx).is_pending()));
        assert!(waits.await);
        drop(first);
        assert!(turns.nobodys().is_none(), "the second is on its way");
    }
}
