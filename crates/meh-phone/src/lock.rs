use meh_link::keys::replace_private;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

const STAYS_OPEN_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Unasked,
    Off,
    On,
}

pub struct Lock {
    file: Option<PathBuf>,
    choice: Choice,
    is_locked: bool,
    away_since: Option<u64>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("lock.json")
}

impl Lock {
    pub fn load(file: PathBuf) -> Self {
        let choice = match std::fs::read(&file) {
            Ok(kept) => serde_json::from_slice(&kept).unwrap_or(Choice::On),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Choice::Unasked,
            Err(_) => Choice::On,
        };
        Self {
            file: Some(file),
            choice,
            is_locked: choice == Choice::On,
            away_since: None,
        }
    }

    pub fn memory() -> Self {
        Self {
            file: None,
            choice: Choice::Unasked,
            is_locked: false,
            away_since: None,
        }
    }

    pub fn choice(&self) -> Choice {
        self.choice
    }

    pub fn is_locked(&self, now_ms: u64) -> bool {
        let is_away_too_long = self
            .away_since
            .is_some_and(|since| now_ms.abs_diff(since) >= STAYS_OPEN_MS);
        self.choice == Choice::On && (self.is_locked || is_away_too_long)
    }

    pub fn choose(&mut self, is_on: bool) -> io::Result<()> {
        let choice = if is_on { Choice::On } else { Choice::Off };
        if let Some(file) = &self.file {
            replace_private(file, &serde_json::to_vec(&choice)?)?;
        }
        self.choice = choice;
        self.unlock();
        Ok(())
    }

    pub fn forget(&mut self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        self.choice = Choice::Unasked;
        self.is_locked = false;
    }

    pub fn lock(&mut self) {
        self.is_locked = true;
    }

    pub fn unlock(&mut self) {
        self.is_locked = false;
        self.away_since = None;
    }

    pub fn leaves(&mut self, now_ms: u64) {
        self.away_since.get_or_insert(now_ms);
    }

    pub fn is_back(&mut self, now_ms: u64) {
        self.is_locked = self.is_locked(now_ms);
        self.away_since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> Lock {
        let mut lock = Lock::memory();
        lock.choose(true).expect("it's chosen");
        lock
    }

    #[test]
    fn it_locks_a_minute_after_you_leave_and_not_before() {
        let mut lock = on();
        lock.leaves(1_000);
        lock.leaves(40_000);
        assert!(!lock.is_locked(60_999));
        assert!(lock.is_locked(61_000));
        lock.is_back(61_000);
        assert!(lock.is_locked(61_001), "coming back doesn't open it");
        lock.unlock();
        assert!(!lock.is_locked(200_000));
    }

    #[test]
    fn a_short_look_elsewhere_doesnt_lock_it() {
        let mut lock = on();
        lock.leaves(1_000);
        lock.is_back(30_000);
        assert!(!lock.is_locked(500_000));
    }

    #[test]
    fn choosing_it_starts_the_minute_again() {
        let mut lock = Lock::memory();
        lock.leaves(1_000);
        lock.choose(true).expect("it's chosen");
        assert!(!lock.is_locked(200_000));
        lock.leaves(200_000);
        assert!(!lock.is_locked(259_999));
        assert!(lock.is_locked(260_000));
    }

    #[test]
    fn setting_the_clock_back_doesnt_keep_it_open() {
        let mut lock = on();
        lock.leaves(10_000_000);
        assert!(lock.is_locked(1_000));
    }

    #[test]
    fn only_a_phone_that_chose_it_is_ever_locked() {
        let mut lock = Lock::memory();
        lock.leaves(0);
        lock.lock();
        assert!(!lock.is_locked(u64::MAX));
    }

    #[test]
    fn it_starts_locked_and_a_choice_it_cant_read_counts_as_on() {
        let home = meh_testing::Folder::new();
        assert_eq!(Lock::load(file(&home)).choice(), Choice::Unasked);
        let mut lock = Lock::load(file(&home));
        lock.choose(true).expect("it's kept");
        assert!(!lock.is_locked(0));
        assert!(Lock::load(file(&home)).is_locked(0));
        lock.choose(false).expect("it's kept");
        assert_eq!(Lock::load(file(&home)).choice(), Choice::Off);
        std::fs::write(file(&home), "?").expect("it's written");
        assert!(Lock::load(file(&home)).is_locked(0));
        lock.forget();
        assert_eq!(Lock::load(file(&home)).choice(), Choice::Unasked);
    }
}
