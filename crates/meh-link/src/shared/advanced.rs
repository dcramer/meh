use crate::{
    shared::Archiving,
    size::{GB, MB, words},
};
use meh_proto::readable::in_an_app;
use serde::{Deserialize, Serialize};
use std::{fmt::Display, ops::RangeInclusive};

const HOUR_MS: u64 = 60 * 60 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;

const TEMPORARY: RangeInclusive<u64> = GB..=100_000 * GB;
const ARCHIVED: RangeInclusive<u64> = 100 * MB..=100_000 * GB;
const FINISHED_DAYS: RangeInclusive<u32> = 1..=365;
const COMPLETED_HOURS: RangeInclusive<u32> = 1..=8760;
const UNUSED_DAYS: RangeInclusive<u32> = 1..=3650;
const ARCHIVED_DAYS: RangeInclusive<u32> = 1..=3650;
const EXPIRED_DAYS: RangeInclusive<u32> = 1..=3650;
const APP_CACHE: RangeInclusive<u64> = 100 * MB..=20 * GB;
const SUBTHREADS: RangeInclusive<u32> = 1..=50;
const PARCEL: RangeInclusive<u64> = MB..=100 * GB;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporaryLimit {
    #[default]
    Automatic,
    Bytes(u64),
    Unlimited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    pub finished_days: Option<u32>,
    #[serde(rename = "worktrees", deserialize_with = "in_an_app::or_usual")]
    pub temporary: TemporaryLimit,
    pub unused_days: Option<u32>,
    pub completed_hours: Option<u32>,
    pub archived_days: Option<u32>,
    pub archived_bytes: Option<u64>,
    pub expired_days: Option<u32>,
    pub app_cache_bytes: u64,
    #[serde(rename = "turns_alone", skip_deserializing)]
    pub turns_for_an_older_mehd: u32,
    pub subthreads: u32,
    pub parcel_bytes: u64,
}

impl Default for Advanced {
    fn default() -> Self {
        Self::USUAL
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    FinishedDays(Option<u32>),
    #[serde(rename = "worktrees")]
    Temporary(TemporaryLimit),
    UnusedDays(Option<u32>),
    CompletedHours(Option<u32>),
    ArchivedDays(Option<u32>),
    ArchivedBytes(Option<u64>),
    ExpiredDays(Option<u32>),
    AppCacheBytes(u64),
    Subthreads(u32),
    ParcelBytes(u64),
    #[serde(rename = "turns_alone")]
    FromAnOlderApp(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expiry {
    pub days: Option<u32>,
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired_days: Option<u32>,
}

impl Expiry {
    pub fn stays_ms(self) -> Option<u64> {
        self.days.map(|days| u64::from(days) * DAY_MS)
    }

    pub fn expired_stays_ms(self) -> Option<u64> {
        self.expired_days.map(|days| u64::from(days) * DAY_MS)
    }

    pub fn is_same_for(self, limit: Limit, other: Self) -> bool {
        match limit {
            Limit::ExpiredDays(_) => self.expired_days == other.expired_days,
            _ => (self.days, self.bytes) == (other.days, other.bytes),
        }
    }
}

impl Advanced {
    pub const USUAL: Self = Self {
        finished_days: Some(1),
        temporary: TemporaryLimit::Automatic,
        unused_days: Some(30),
        completed_hours: Some(1),
        archived_days: Some(30),
        archived_bytes: None,
        expired_days: None,
        app_cache_bytes: 200 * MB,
        turns_for_an_older_mehd: u32::MAX,
        subthreads: 6,
        parcel_bytes: 10 * GB,
    };

    pub fn finished_stays_ms(&self) -> Option<u64> {
        self.finished_days.map(|days| u64::from(days) * DAY_MS)
    }

    pub fn archiving(&self) -> Archiving {
        let completed = self.completed_hours;
        Archiving {
            completed_after_ms: completed.map(|hours| u64::from(hours) * HOUR_MS),
            unused_after_ms: self.unused_days.map(|days| u64::from(days) * DAY_MS),
        }
    }

    pub fn expiry(&self) -> Expiry {
        Expiry {
            days: self.archived_days,
            bytes: self.archived_bytes,
            expired_days: self.expired_days,
        }
    }

    pub fn set(&mut self, limit: Limit) -> Result<(), String> {
        fn within<T: PartialOrd, W: Display>(
            all: &RangeInclusive<T>,
            it: &T,
            words: impl Fn(&T) -> W,
        ) -> Result<(), String> {
            let (least, most) = (words(all.start()), words(all.end()));
            let is_little = it < all.start();
            let too = if is_little { "small" } else { "big" };
            let why = || format!("{} is too {too}. It can be {least} to {most}.", words(it));
            all.contains(it).then_some(()).ok_or_else(why)
        }
        let size = |bytes: &u64| words(*bytes);
        let number = |number: &u32| *number;
        match limit {
            Limit::FinishedDays(days) => {
                if let Some(days) = &days {
                    within(&FINISHED_DAYS, days, number)?;
                }
                self.finished_days = days;
            }
            Limit::Temporary(most) => {
                if let TemporaryLimit::Bytes(bytes) = &most {
                    within(&TEMPORARY, bytes, size)?;
                }
                self.temporary = most;
            }
            Limit::UnusedDays(days) => {
                if let Some(days) = &days {
                    within(&UNUSED_DAYS, days, number)?;
                }
                self.unused_days = days;
            }
            Limit::CompletedHours(hours) => {
                if let Some(hours) = &hours {
                    within(&COMPLETED_HOURS, hours, number)?;
                }
                self.completed_hours = hours;
            }
            Limit::ArchivedDays(days) => {
                if let Some(days) = &days {
                    within(&ARCHIVED_DAYS, days, number)?;
                }
                self.archived_days = days;
            }
            Limit::ArchivedBytes(most) => {
                if let Some(bytes) = &most {
                    within(&ARCHIVED, bytes, size)?;
                }
                self.archived_bytes = most;
            }
            Limit::ExpiredDays(days) => {
                if let Some(days) = &days {
                    within(&EXPIRED_DAYS, days, number)?;
                }
                self.expired_days = days;
            }
            Limit::AppCacheBytes(bytes) => {
                within(&APP_CACHE, &bytes, size)?;
                self.app_cache_bytes = bytes;
            }
            Limit::Subthreads(most) => {
                within(&SUBTHREADS, &most, number)?;
                self.subthreads = most;
            }
            Limit::ParcelBytes(bytes) => {
                within(&PARCEL, &bytes, size)?;
                self.parcel_bytes = bytes;
            }
            Limit::FromAnOlderApp(_) => {
                return Err("Threads have no limit on turns anymore. Update the app.".to_owned());
            }
        }
        Ok(())
    }
}

impl Limit {
    pub fn describe(self) -> String {
        match self {
            Self::FinishedDays(Some(1)) => {
                "let unused worktrees and sandboxes be removed after 1 day".to_owned()
            }
            Self::FinishedDays(Some(days)) => {
                format!("let unused worktrees and sandboxes be removed after {days} days")
            }
            Self::FinishedDays(None) => {
                "let unused worktrees and sandboxes be removed once archived".to_owned()
            }
            Self::Temporary(TemporaryLimit::Automatic) => {
                "let worktrees and sandboxes be removed sooner when a disk is low".to_owned()
            }
            Self::Temporary(TemporaryLimit::Bytes(bytes)) => {
                let size = words(bytes);
                format!("limited worktrees and sandboxes to {size} on each device")
            }
            Self::Temporary(TemporaryLimit::Unlimited) => {
                "let no worktrees and sandboxes be removed sooner".to_owned()
            }
            Self::UnusedDays(Some(1)) => {
                "let threads be archived after 1 day without use".to_owned()
            }
            Self::UnusedDays(Some(days)) => {
                format!("let threads be archived after {days} days without use")
            }
            Self::UnusedDays(None) => "turned off archiving unused threads".to_owned(),
            Self::CompletedHours(Some(1)) => {
                "let completed threads be archived after 1 hour without use".to_owned()
            }
            Self::CompletedHours(Some(hours)) => {
                format!("let completed threads be archived after {hours} hours without use")
            }
            Self::CompletedHours(None) => {
                "let completed threads be archived like other threads".to_owned()
            }
            Self::ArchivedDays(Some(1)) => {
                "let threads expire 1 day after they're archived".to_owned()
            }
            Self::ArchivedDays(Some(days)) => {
                format!("let threads expire {days} days after they're archived")
            }
            Self::ArchivedDays(None) => "turned off expiring threads by age".to_owned(),
            Self::ArchivedBytes(Some(bytes)) => {
                format!(
                    "limited archived threads to {} on each device",
                    words(bytes)
                )
            }
            Self::ArchivedBytes(None) => "took the size limit off archived threads".to_owned(),
            Self::ExpiredDays(Some(1)) => {
                "let threads be deleted 1 day after they expire".to_owned()
            }
            Self::ExpiredDays(Some(days)) => {
                format!("let threads be deleted {days} days after they expire")
            }
            Self::ExpiredDays(None) => "turned off deleting expired threads".to_owned(),
            Self::AppCacheBytes(bytes) => format!("limited the app's cache to {}", words(bytes)),
            Self::Subthreads(most) => format!("let a thread run {most} subthreads at once"),
            Self::ParcelBytes(bytes) => {
                format!("let agents send {} to another device at once", words(bytes))
            }
            Self::FromAnOlderApp(_) => "asked for a limit that this meh doesn't have".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_one_doesnt_say_is_as_it_was() {
        let read = |json| serde_json::from_value::<Advanced>(json).unwrap();
        assert_eq!(read(json!({})), Advanced::default());
        let forever = read(json!({ "archived_days": null }));
        assert_eq!(forever.expiry().stays_ms(), None);
        let some = read(json!({ "worktrees": { "bytes": 5 }, "archived_days": 7 }));
        assert_eq!(some.temporary, TemporaryLimit::Bytes(5));
        assert_eq!(some.expiry().stays_ms(), Some(7 * DAY_MS));
        let limited = read(json!({ "turns_alone": 32, "subthreads": 4 }));
        assert_eq!(limited.subthreads, 4);
        let turns = json!(limited)["turns_alone"].clone();
        assert_eq!(turns, json!(u32::MAX), "an older mehd never gets there");
    }

    #[test]
    fn an_older_app_hears_that_turns_have_no_limit() {
        let limit = serde_json::from_value::<Limit>(json!({ "turns_alone": 16 })).unwrap();
        let mut advanced = Advanced::default();
        let why = advanced.set(limit).unwrap_err();
        assert_eq!(
            why,
            "Threads have no limit on turns anymore. Update the app."
        );
        assert_eq!(advanced, Advanced::default());
    }

    #[test]
    fn a_limit_changes_only_its_own_and_only_to_what_works() {
        let mut advanced = Advanced::default();
        let nothing = [
            Limit::FinishedDays(Some(0)),
            Limit::Temporary(TemporaryLimit::Bytes(0)),
            Limit::UnusedDays(Some(0)),
            Limit::CompletedHours(Some(0)),
            Limit::ArchivedDays(Some(0)),
            Limit::ArchivedBytes(Some(MB)),
            Limit::ExpiredDays(Some(0)),
            Limit::AppCacheBytes(0),
            Limit::Subthreads(0),
            Limit::ParcelBytes(u64::MAX),
        ];
        for limit in nothing {
            assert!(advanced.set(limit).is_err(), "{limit:?}");
        }
        assert_eq!(advanced, Advanced::default());
        let tiny = advanced.set(Limit::AppCacheBytes(MB)).unwrap_err();
        assert_eq!(tiny, "1 MB is too small. It can be 100 MB to 20 GB.");
        advanced.set(Limit::ArchivedDays(None)).unwrap();
        let wanted = Advanced {
            archived_days: None,
            ..Advanced::default()
        };
        assert_eq!(advanced, wanted);
    }
}
