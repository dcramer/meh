use crate::commands::Asked;
use meh_link::keys::replace_private;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const STAYS_OPEN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub struct Moment {
    wall_ms: u64,
    awake: Instant,
}

impl Moment {
    pub fn now() -> Self {
        Self {
            wall_ms: meh_client::now_ms(),
            awake: Instant::now(),
        }
    }

    fn since(self, before: Self) -> Duration {
        let on_the_clock = Duration::from_millis(self.wall_ms.abs_diff(before.wall_ms));
        on_the_clock.max(self.awake.saturating_duration_since(before.awake))
    }
}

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
    away_since: Option<Moment>,
    pub waits: Vec<Asked>,
    told: Option<Value>,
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
            waits: Vec::new(),
            told: None,
        }
    }

    pub fn memory() -> Self {
        Self {
            file: None,
            choice: Choice::Unasked,
            is_locked: false,
            away_since: None,
            waits: Vec::new(),
            told: None,
        }
    }

    pub fn turns_into(&mut self, other: Self) {
        let told = self.told.take();
        *self = Self { told, ..other };
    }

    pub fn news(&mut self, now: Moment, could_ask: bool) -> Option<Value> {
        let said = json!({
            "heard": "lock",
            "is_on": self.choice == Choice::On,
            "is_locked": self.is_locked(now),
            "is_unasked": self.choice == Choice::Unasked && could_ask,
        });
        if self.told.as_ref() == Some(&said) {
            return None;
        }
        self.told = Some(said.clone());
        Some(said)
    }

    pub fn is_locked(&self, now: Moment) -> bool {
        let is_away_too_long = self
            .away_since
            .is_some_and(|since| now.since(since) >= STAYS_OPEN);
        self.choice == Choice::On && (self.is_locked || is_away_too_long)
    }

    pub fn locks_in(&self, now: Moment) -> Option<Duration> {
        let since = self.away_since.filter(|_| self.choice == Choice::On)?;
        (!self.is_locked(now)).then(|| STAYS_OPEN.saturating_sub(now.since(since)))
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
        self.unlock();
    }

    pub fn lock(&mut self) {
        self.is_locked = true;
    }

    pub fn unlock(&mut self) {
        self.is_locked = false;
        self.away_since = None;
    }

    pub fn leaves(&mut self, now: Moment) {
        self.away_since.get_or_insert(now);
    }

    pub fn is_back(&mut self, now: Moment) {
        self.is_locked = self.is_locked(now);
        self.away_since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Moment {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let start = *START.get_or_init(Instant::now);
        Moment {
            wall_ms: ms,
            awake: start + Duration::from_millis(ms),
        }
    }

    fn on() -> Lock {
        let mut lock = Lock::memory();
        lock.choose(true).expect("it's chosen");
        lock
    }

    #[test]
    fn it_locks_a_minute_after_you_leave_and_not_before() {
        let mut lock = on();
        lock.leaves(at(1_000));
        lock.leaves(at(40_000));
        assert!(!lock.is_locked(at(60_999)));
        assert!(lock.is_locked(at(61_000)));
        lock.is_back(at(61_000));
        assert!(lock.is_locked(at(61_001)), "coming back doesn't open it");
        lock.unlock();
        assert!(!lock.is_locked(at(200_000)));
    }

    #[test]
    fn a_short_look_elsewhere_doesnt_lock_it() {
        let mut lock = on();
        lock.leaves(at(1_000));
        lock.is_back(at(30_000));
        assert!(!lock.is_locked(at(500_000)));
    }

    #[test]
    fn choosing_it_starts_the_minute_again() {
        let mut lock = Lock::memory();
        lock.leaves(at(1_000));
        lock.choose(true).expect("it's chosen");
        assert!(!lock.is_locked(at(200_000)));
        lock.leaves(at(200_000));
        assert!(!lock.is_locked(at(259_999)));
        assert!(lock.is_locked(at(260_000)));
    }

    #[test]
    fn setting_the_clock_back_doesnt_keep_it_open() {
        let mut lock = on();
        lock.leaves(at(10_000_000));
        assert!(lock.is_locked(at(1_000)));
        let set_back_to_when_you_left = Moment {
            wall_ms: 10_000_000,
            ..at(10_060_000)
        };
        assert!(lock.is_locked(set_back_to_when_you_left));
    }

    #[test]
    fn it_says_how_long_until_it_locks_while_youre_away() {
        let mut lock = on();
        assert_eq!(lock.locks_in(at(0)), None);
        lock.leaves(at(1_000));
        assert_eq!(lock.locks_in(at(21_000)), Some(Duration::from_secs(40)));
        assert_eq!(lock.locks_in(at(61_000)), None, "it's locked");
        lock.forget();
        assert_eq!(lock.locks_in(at(21_000)), None);
    }

    #[test]
    fn only_a_phone_that_chose_it_is_ever_locked() {
        let mut lock = Lock::memory();
        lock.leaves(at(0));
        lock.lock();
        assert!(!lock.is_locked(at(10_000_000)));
    }

    #[test]
    fn it_starts_locked_and_a_choice_it_cant_read_counts_as_on() {
        let home = meh_testing::TestDir::new();
        assert_eq!(Lock::load(file(&home)).choice, Choice::Unasked);
        let mut lock = Lock::load(file(&home));
        lock.choose(true).expect("it's kept");
        assert!(!lock.is_locked(at(0)));
        assert!(Lock::load(file(&home)).is_locked(at(0)));
        lock.choose(false).expect("it's kept");
        assert_eq!(Lock::load(file(&home)).choice, Choice::Off);
        std::fs::write(file(&home), "?").expect("it's written");
        assert!(Lock::load(file(&home)).is_locked(at(0)));
        lock.forget();
        assert_eq!(Lock::load(file(&home)).choice, Choice::Unasked);
    }
}
