use crate::{
    byte_size::{GB, MB, format_bytes},
    shared::Archiving,
};
use meh_proto::{compat_serde::lenient_de, formatting::count};
use serde::{Deserialize, Serialize};
use std::{fmt::Display, ops::RangeInclusive};

const HOUR_MS: u64 = 60 * 60 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;

const TEMPORARY: RangeInclusive<u64> = GB..=100_000 * GB;
const ARCHIVED: RangeInclusive<u64> = 100 * MB..=100_000 * GB;
const FINISHED_DAYS: RangeInclusive<u32> = 1..=365;
const HIDE_READ_HOURS: RangeInclusive<u32> = 1..=8760;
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
pub struct SystemLimits {
    pub finished_days: Option<u32>,
    #[serde(rename = "worktrees", deserialize_with = "lenient_de::or_usual")]
    pub temporary: TemporaryLimit,
    pub hide_read_hours: Option<u32>,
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
    #[serde(rename = "spaces", skip_deserializing)]
    pub spaces_for_an_older_mehd: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automations: bool,
}

impl Default for SystemLimits {
    fn default() -> Self {
        Self::USUAL
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitChange {
    FinishedDays(Option<u32>),
    #[serde(rename = "worktrees")]
    Temporary(TemporaryLimit),
    HideReadHours(Option<u32>),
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
    #[serde(rename = "spaces")]
    SpacesFromAnOlderApp(bool),
    Automations(bool),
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
}

impl SystemLimits {
    pub const USUAL: Self = Self {
        finished_days: Some(1),
        temporary: TemporaryLimit::Automatic,
        hide_read_hours: Some(24),
        unused_days: Some(30),
        completed_hours: Some(1),
        archived_days: Some(30),
        archived_bytes: None,
        expired_days: None,
        app_cache_bytes: 200 * MB,
        turns_for_an_older_mehd: u32::MAX,
        subthreads: 6,
        parcel_bytes: 10 * GB,
        spaces_for_an_older_mehd: true,
        automations: false,
    };

    pub fn finished_stays_ms(&self) -> Option<u64> {
        self.finished_days.map(|days| u64::from(days) * DAY_MS)
    }

    pub fn hide_read_after_ms(&self) -> Option<u64> {
        self.hide_read_hours.map(|hours| u64::from(hours) * HOUR_MS)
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

    pub fn set(&mut self, limit: LimitChange) -> Result<(), String> {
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
        let size = |bytes: &u64| format_bytes(*bytes);
        let number = |number: &u32| *number;
        match limit {
            LimitChange::FinishedDays(days) => {
                if let Some(days) = &days {
                    within(&FINISHED_DAYS, days, number)?;
                }
                self.finished_days = days;
            }
            LimitChange::Temporary(most) => {
                if let TemporaryLimit::Bytes(bytes) = &most {
                    within(&TEMPORARY, bytes, size)?;
                }
                self.temporary = most;
            }
            LimitChange::HideReadHours(hours) => {
                if let Some(hours) = &hours {
                    within(&HIDE_READ_HOURS, hours, number)?;
                }
                self.hide_read_hours = hours;
            }
            LimitChange::UnusedDays(days) => {
                if let Some(days) = &days {
                    within(&UNUSED_DAYS, days, number)?;
                }
                self.unused_days = days;
            }
            LimitChange::CompletedHours(hours) => {
                if let Some(hours) = &hours {
                    within(&COMPLETED_HOURS, hours, number)?;
                }
                self.completed_hours = hours;
            }
            LimitChange::ArchivedDays(days) => {
                if let Some(days) = &days {
                    within(&ARCHIVED_DAYS, days, number)?;
                }
                self.archived_days = days;
            }
            LimitChange::ArchivedBytes(most) => {
                if let Some(bytes) = &most {
                    within(&ARCHIVED, bytes, size)?;
                }
                self.archived_bytes = most;
            }
            LimitChange::ExpiredDays(days) => {
                if let Some(days) = &days {
                    within(&EXPIRED_DAYS, days, number)?;
                }
                self.expired_days = days;
            }
            LimitChange::AppCacheBytes(bytes) => {
                within(&APP_CACHE, &bytes, size)?;
                self.app_cache_bytes = bytes;
            }
            LimitChange::Subthreads(most) => {
                within(&SUBTHREADS, &most, number)?;
                self.subthreads = most;
            }
            LimitChange::ParcelBytes(bytes) => {
                within(&PARCEL, &bytes, size)?;
                self.parcel_bytes = bytes;
            }
            LimitChange::Automations(on) => self.automations = on,
            LimitChange::SpacesFromAnOlderApp(_) => {
                return Err("Spaces are always on now. Update the app.".to_owned());
            }
            LimitChange::FromAnOlderApp(_) => {
                return Err("Threads have no limit on turns anymore. Update the app.".to_owned());
            }
        }
        Ok(())
    }
}

impl LimitChange {
    pub fn describe(self) -> String {
        match self {
            Self::FinishedDays(Some(days)) => {
                let after = count(days.into(), "day");
                format!("let unused worktrees and sandboxes be removed after {after}")
            }
            Self::FinishedDays(None) => {
                "let unused worktrees and sandboxes be removed once archived".to_owned()
            }
            Self::Temporary(TemporaryLimit::Automatic) => {
                "let worktrees and sandboxes be removed sooner when a disk is low".to_owned()
            }
            Self::Temporary(TemporaryLimit::Bytes(bytes)) => {
                let size = format_bytes(bytes);
                format!("limited worktrees and sandboxes to {size} on each device")
            }
            Self::Temporary(TemporaryLimit::Unlimited) => {
                "let no worktrees and sandboxes be removed sooner".to_owned()
            }
            Self::HideReadHours(Some(hours)) => {
                let after = count(hours.into(), "hour");
                format!("let read threads move to Older after {after}")
            }
            Self::HideReadHours(None) => "turned off hiding read threads by age".to_owned(),
            Self::UnusedDays(Some(days)) => {
                let after = count(days.into(), "day");
                format!("let threads be archived after {after} without use")
            }
            Self::UnusedDays(None) => "turned off archiving unused threads".to_owned(),
            Self::CompletedHours(Some(hours)) => {
                let after = count(hours.into(), "hour");
                format!("let completed subthreads be archived after {after} without use")
            }
            Self::CompletedHours(None) => {
                "let completed subthreads be archived like other threads".to_owned()
            }
            Self::ArchivedDays(Some(days)) => {
                let after = count(days.into(), "day");
                format!("let threads expire {after} after they're archived")
            }
            Self::ArchivedDays(None) => "turned off expiring threads by age".to_owned(),
            Self::ArchivedBytes(Some(bytes)) => {
                format!(
                    "limited archived threads to {} on each device",
                    format_bytes(bytes)
                )
            }
            Self::ArchivedBytes(None) => "took the size limit off archived threads".to_owned(),
            Self::ExpiredDays(Some(days)) => {
                let after = count(days.into(), "day");
                format!("let threads be deleted {after} after they expire")
            }
            Self::ExpiredDays(None) => "turned off deleting expired threads".to_owned(),
            Self::AppCacheBytes(bytes) => {
                format!("limited the app's cache to {}", format_bytes(bytes))
            }
            Self::Subthreads(most) => format!("let a thread run {most} subthreads at once"),
            Self::ParcelBytes(bytes) => {
                format!(
                    "let agents send {} to another device at once",
                    format_bytes(bytes)
                )
            }
            Self::SpacesFromAnOlderApp(_) => {
                "asked to change Spaces, which are always on now".to_owned()
            }
            Self::Automations(true) => "turned Automations on".to_owned(),
            Self::Automations(false) => "turned Automations off".to_owned(),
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
        let read = |json| serde_json::from_value::<SystemLimits>(json).unwrap();
        assert_eq!(read(json!({})), SystemLimits::default());
        assert_eq!(read(json!({})).hide_read_after_ms(), Some(24 * HOUR_MS));
        let forever = read(json!({ "archived_days": null, "hide_read_hours": null }));
        assert_eq!(forever.expiry().stays_ms(), None);
        assert_eq!(forever.hide_read_after_ms(), None);
        let some =
            read(json!({ "worktrees": { "bytes": 5 }, "archived_days": 7, "hide_read_hours": 72 }));
        assert_eq!(some.temporary, TemporaryLimit::Bytes(5));
        assert_eq!(some.expiry().stays_ms(), Some(7 * DAY_MS));
        assert_eq!(some.hide_read_after_ms(), Some(72 * HOUR_MS));
        let limited = read(json!({ "turns_alone": 32, "subthreads": 4 }));
        assert_eq!(limited.subthreads, 4);
        let turns = json!(limited)["turns_alone"].clone();
        assert_eq!(turns, json!(u32::MAX), "an older mehd never gets there");
        for persisted in [json!({ "spaces": false }), json!({ "spaces": true })] {
            let loaded = read(persisted);
            assert_eq!(loaded, SystemLimits::default());
            assert_eq!(
                json!(loaded)["spaces"],
                json!(true),
                "an older mehd or app treats Spaces as on"
            );
        }
    }

    #[test]
    fn an_older_app_hears_that_spaces_are_always_on() {
        for on in [false, true] {
            let limit = serde_json::from_value::<LimitChange>(json!({ "spaces": on })).unwrap();
            let mut advanced = SystemLimits::default();
            let why = advanced.set(limit).unwrap_err();
            assert_eq!(why, "Spaces are always on now. Update the app.");
            assert_eq!(advanced, SystemLimits::default());
        }
    }

    #[test]
    fn an_older_app_hears_that_turns_have_no_limit() {
        let limit = serde_json::from_value::<LimitChange>(json!({ "turns_alone": 16 })).unwrap();
        let mut advanced = SystemLimits::default();
        let why = advanced.set(limit).unwrap_err();
        assert_eq!(
            why,
            "Threads have no limit on turns anymore. Update the app."
        );
        assert_eq!(advanced, SystemLimits::default());
    }

    #[test]
    fn a_limit_changes_only_its_own_and_only_to_what_works() {
        let mut advanced = SystemLimits::default();
        let nothing = [
            LimitChange::FinishedDays(Some(0)),
            LimitChange::Temporary(TemporaryLimit::Bytes(0)),
            LimitChange::HideReadHours(Some(0)),
            LimitChange::HideReadHours(Some(8761)),
            LimitChange::UnusedDays(Some(0)),
            LimitChange::CompletedHours(Some(0)),
            LimitChange::ArchivedDays(Some(0)),
            LimitChange::ArchivedBytes(Some(MB)),
            LimitChange::ExpiredDays(Some(0)),
            LimitChange::AppCacheBytes(0),
            LimitChange::Subthreads(0),
            LimitChange::ParcelBytes(u64::MAX),
        ];
        for limit in nothing {
            assert!(advanced.set(limit).is_err(), "{limit:?}");
        }
        assert_eq!(advanced, SystemLimits::default());
        let tiny = advanced.set(LimitChange::AppCacheBytes(MB)).unwrap_err();
        assert_eq!(tiny, "1 MB is too small. It can be 100 MB to 20 GB.");
        advanced.set(LimitChange::HideReadHours(None)).unwrap();
        advanced.set(LimitChange::ArchivedDays(None)).unwrap();
        let wanted = SystemLimits {
            hide_read_hours: None,
            archived_days: None,
            ..SystemLimits::default()
        };
        assert_eq!(advanced, wanted);
    }
}
