use crate::{archived::Asks, formatting};
use meh_link::{
    api::{settings::Change, threads::CountExpiring},
    byte_size::{GB, MB, format_bytes as size, parse_bytes},
    copy::sentence,
    shared::limits::{LimitChange, SystemLimits, TemporaryLimit},
};

const FINISHED_DAYS: [u32; 3] = [1, 3, 7];
const HIDE_READ_HOURS: [u32; 4] = [12, 24, 3 * 24, 7 * 24];
const UNUSED_DAYS: [u32; 3] = [7, 30, 90];
const COMPLETED_HOURS: [u32; 3] = [1, 24, 7 * 24];
const ARCHIVED_DAYS: [u32; 4] = [7, 30, 90, 365];
const EXPIRED_DAYS: [u32; 3] = [30, 90, 365];
const SUBTHREADS: [u32; 5] = [2, 4, 6, 12, 24];
const TEMPORARY: [u64; 3] = [50 * GB, 100 * GB, 200 * GB];
const ARCHIVED: [u64; 3] = [5 * GB, 10 * GB, 50 * GB];
const APP_CACHE: [u64; 3] = [200 * MB, GB, 5 * GB];
const PARCEL: [u64; 3] = [GB, 10 * GB, 50 * GB];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sized {
    Temporary,
    Archived,
    AppCache,
    Parcel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Set(LimitChange),
    Custom(Sized),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub words: String,
    pub pick: Pick,
    pub is_on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub limit: LimitChange,
    pub now: String,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: &'static str,
    pub rows: Vec<Row>,
}

impl Row {
    fn new(
        [id, name, detail]: [&'static str; 3],
        now: LimitChange,
        all: impl IntoIterator<Item = Pick>,
    ) -> Self {
        let choice = |pick| Choice {
            words: match pick {
                Pick::Set(limit) => said(limit),
                Pick::Custom(_) => "Custom…".to_owned(),
            },
            pick,
            is_on: pick == Pick::Set(now),
        };
        Self {
            id,
            name,
            detail,
            limit: now,
            now: said(now),
            choices: all.into_iter().map(choice).collect(),
        }
    }
}

fn said(limit: LimitChange) -> String {
    let days = |days: u32| match days {
        365 => "1 year".to_owned(),
        days => formatting::count(u64::from(days), "day"),
    };
    match limit {
        LimitChange::HideReadHours(Some(hours)) => {
            let after = match hours {
                hours if hours > 24 && hours % 24 == 0 => days(hours / 24),
                hours => formatting::count(u64::from(hours), "hour"),
            };
            format!("After {after}")
        }
        LimitChange::UnusedDays(Some(most)) | LimitChange::FinishedDays(Some(most)) => {
            format!("After {} idle", days(most))
        }
        LimitChange::CompletedHours(Some(hours)) => {
            let after = match hours % 24 {
                0 => days(hours / 24),
                _ => formatting::count(u64::from(hours), "hour"),
            };
            format!("After {after} idle")
        }
        LimitChange::CompletedHours(None) => "Like other threads".to_owned(),
        LimitChange::ArchivedDays(Some(most)) => format!("{} after archiving", days(most)),
        LimitChange::ExpiredDays(Some(most)) => format!("{} after expiring", days(most)),
        LimitChange::FinishedDays(None) => "When archived".to_owned(),
        LimitChange::Temporary(TemporaryLimit::Automatic) => "When disk is low".to_owned(),
        LimitChange::Temporary(TemporaryLimit::Bytes(bytes)) => {
            format!("Over {} on a device", size(bytes))
        }
        LimitChange::HideReadHours(None)
        | LimitChange::UnusedDays(None)
        | LimitChange::ArchivedDays(None)
        | LimitChange::ExpiredDays(None)
        | LimitChange::Temporary(TemporaryLimit::Unlimited) => "Never".to_owned(),
        LimitChange::ArchivedBytes(Some(bytes)) => format!("{} on a device", size(bytes)),
        LimitChange::ArchivedBytes(None) => "No limit".to_owned(),
        LimitChange::AppCacheBytes(bytes) => format!("{} per computer", size(bytes)),
        LimitChange::ParcelBytes(bytes) => format!("Up to {}", size(bytes)),
        LimitChange::Subthreads(most) => format!("{most} per thread"),
        LimitChange::Spaces(true) | LimitChange::Automations(true) => "On".to_owned(),
        LimitChange::Spaces(false) | LimitChange::Automations(false) => "Off".to_owned(),
        LimitChange::FromAnOlderApp(most) => most.to_string(),
    }
}

impl Sized {
    fn example(self) -> u64 {
        match self {
            Self::Temporary | Self::Archived => 100 * GB,
            Self::AppCache => 500 * MB,
            Self::Parcel => 20 * GB,
        }
    }

    fn limit(self, bytes: u64) -> LimitChange {
        match self {
            Self::Temporary => LimitChange::Temporary(TemporaryLimit::Bytes(bytes)),
            Self::Archived => LimitChange::ArchivedBytes(Some(bytes)),
            Self::AppCache => LimitChange::AppCacheBytes(bytes),
            Self::Parcel => LimitChange::ParcelBytes(bytes),
        }
    }

    pub fn placeholder(self) -> String {
        size(self.example())
    }

    pub fn read(self, words: &str) -> Result<LimitChange, String> {
        let why = || format!("That isn't a size, such as {}.", self.placeholder());
        parse_bytes(words)
            .map(|bytes| self.limit(bytes))
            .ok_or_else(why)
    }

    fn among(self, usual: &[u64], now: Option<u64>) -> impl Iterator<Item = Pick> {
        let sizes = among(usual, now).into_iter();
        let sizes = sizes.map(move |bytes| Pick::Set(self.limit(bytes)));
        sizes.chain([Pick::Custom(self)])
    }
}

pub fn among<T: Ord + Copy>(usual: &[T], now: Option<T>) -> Vec<T> {
    let mut all: Vec<_> = usual.iter().copied().chain(now).collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn times(
    usual: &[u32],
    now: Option<u32>,
    limit: impl Fn(Option<u32>) -> LimitChange,
) -> impl Iterator<Item = Pick> {
    let times = among(usual, now).into_iter().map(Some).chain([None]);
    times.map(move |time| Pick::Set(limit(time)))
}

pub fn sections(now: &SystemLimits) -> [Section; 5] {
    [
        Section {
            name: "Old threads",
            rows: vec![
                Row::new(
                    [
                        "hide-read",
                        "Hide read threads",
                        "Move to Older after reading. Except pinned, unread, or needing you.",
                    ],
                    LimitChange::HideReadHours(now.hide_read_hours),
                    times(
                        &HIDE_READ_HOURS,
                        now.hide_read_hours,
                        LimitChange::HideReadHours,
                    ),
                ),
                Row::new(
                    [
                        "archives",
                        "Archive threads",
                        "Except pinned, unread, or with an open pull request.",
                    ],
                    LimitChange::UnusedDays(now.unused_days),
                    times(&UNUSED_DAYS, now.unused_days, LimitChange::UnusedDays),
                ),
                Row::new(
                    [
                        "archives-completed",
                        "Archive completed subthreads",
                        match now.completed_hours {
                            Some(_) => "When the pull request is merged or closed, even if unread.",
                            None => "When the pull request is merged or closed.",
                        },
                    ],
                    LimitChange::CompletedHours(now.completed_hours),
                    times(
                        &COMPLETED_HOURS,
                        now.completed_hours,
                        LimitChange::CompletedHours,
                    ),
                ),
                Row::new(
                    [
                        "expires",
                        "Expire archived threads",
                        "You can still read them, but not continue them. Attachments, output and uncommitted changes are deleted.",
                    ],
                    LimitChange::ArchivedDays(now.archived_days),
                    times(&ARCHIVED_DAYS, now.archived_days, LimitChange::ArchivedDays),
                ),
                Row::new(
                    [
                        "archived-limit",
                        "Size limit for archived threads",
                        "Over it, the least recently used expire early.",
                    ],
                    LimitChange::ArchivedBytes(now.archived_bytes),
                    Sized::Archived
                        .among(&ARCHIVED, now.archived_bytes)
                        .chain([Pick::Set(LimitChange::ArchivedBytes(None))]),
                ),
                Row::new(
                    [
                        "deletes",
                        "Delete expired threads",
                        "Deletes the conversation too.",
                    ],
                    LimitChange::ExpiredDays(now.expired_days),
                    times(&EXPIRED_DAYS, now.expired_days, LimitChange::ExpiredDays),
                ),
            ],
        },
        Section {
            name: "Habitats",
            rows: vec![
                Row::new(
                    [
                        "removes",
                        "Remove unused worktrees and sandboxes",
                        "Your next message brings one back with its uncommitted changes, but not files Git ignores.",
                    ],
                    LimitChange::FinishedDays(now.finished_days),
                    times(&FINISHED_DAYS, now.finished_days, LimitChange::FinishedDays),
                ),
                Row::new(
                    [
                        "removes-sooner",
                        "Remove sooner",
                        "Starts with the least recently used.",
                    ],
                    LimitChange::Temporary(now.temporary),
                    [Pick::Set(LimitChange::Temporary(TemporaryLimit::Automatic))]
                        .into_iter()
                        .chain(Sized::Temporary.among(
                            &TEMPORARY,
                            match now.temporary {
                                TemporaryLimit::Bytes(bytes) => Some(bytes),
                                TemporaryLimit::Automatic | TemporaryLimit::Unlimited => None,
                            },
                        ))
                        .chain([Pick::Set(LimitChange::Temporary(TemporaryLimit::Unlimited))]),
                ),
            ],
        },
        Section {
            name: "Agents",
            rows: vec![
                Row::new(
                    ["subthreads", "Subthreads at once", ""],
                    LimitChange::Subthreads(now.subthreads),
                    among(&SUBTHREADS, Some(now.subthreads))
                        .into_iter()
                        .map(|most| Pick::Set(LimitChange::Subthreads(most))),
                ),
                Row::new(
                    [
                        "parcel-size",
                        "Files between devices",
                        "The most an agent can send with one message.",
                    ],
                    LimitChange::ParcelBytes(now.parcel_bytes),
                    Sized::Parcel.among(&PARCEL, Some(now.parcel_bytes)),
                ),
            ],
        },
        Section {
            name: "Desktop app",
            rows: vec![Row::new(
                [
                    "app-cache",
                    "App cache limit",
                    "Threads and pictures you've seen open at once.",
                ],
                LimitChange::AppCacheBytes(now.app_cache_bytes),
                Sized::AppCache.among(&APP_CACHE, Some(now.app_cache_bytes)),
            )],
        },
        Section {
            name: "Experimental",
            rows: vec![
                Row::new(
                    [
                        "spaces",
                        "Spaces",
                        "Persistent threads with their own folder, brief, and memory.",
                    ],
                    LimitChange::Spaces(now.spaces),
                    [false, true].map(|on| Pick::Set(LimitChange::Spaces(on))),
                ),
                Row::new(
                    [
                        "automations",
                        "Automations",
                        "Scheduled tasks that run in the background and report when something matters.",
                    ],
                    LimitChange::Automations(now.automations),
                    [false, true].map(|on| Pick::Set(LimitChange::Automations(on))),
                ),
            ],
        },
    ]
}

pub fn change(now: &SystemLimits, limit: LimitChange) -> Change {
    let may_expire = matches!(
        limit,
        LimitChange::ArchivedDays(Some(_))
            | LimitChange::ArchivedBytes(Some(_))
            | LimitChange::ExpiredDays(Some(_))
    );
    Change::Advanced {
        limit,
        from: may_expire.then(|| now.expiry()),
    }
}

pub fn expires_sooner(now: &SystemLimits, limit: LimitChange) -> Option<CountExpiring> {
    let is_sooner = match limit {
        LimitChange::ArchivedDays(Some(days)) => now.archived_days.is_none_or(|now| days < now),
        LimitChange::ArchivedBytes(Some(most)) => now.archived_bytes.is_none_or(|now| most < now),
        LimitChange::ExpiredDays(Some(days)) => now.expired_days.is_none_or(|now| days < now),
        _ => false,
    };
    let mut wanted = *now;
    wanted.set(limit).ok()?;
    is_sooner.then_some(CountExpiring {
        from_days: now.archived_days,
        from_bytes: now.archived_bytes,
        days: wanted.archived_days,
        bytes: wanted.archived_bytes,
        from_expired_days: now.expired_days,
        expired_days: wanted.expired_days,
    })
}

pub fn asks_to_go(limit: LimitChange, threads: Option<usize>) -> Option<Asks> {
    match limit {
        LimitChange::ExpiredDays(_) => asks_to_delete(limit, threads),
        _ => asks_to_expire(limit, threads),
    }
}

fn asks_to_delete(limit: LimitChange, threads: Option<usize>) -> Option<Asks> {
    let counted = threads.map(|threads| formatting::count(threads as u64, "thread"));
    let which = counted.as_deref().unwrap_or("Threads expired longer ago");
    let conversations = match threads {
        Some(1) => "its conversation",
        _ => "their conversations",
    };
    let them = counted.as_deref().unwrap_or("them");
    (threads != Some(0)).then(|| Asks {
        title: format!("Delete threads {}?", said(limit)),
        text: format!("{which} and {conversations} will be deleted for good."),
        button: format!("Delete {them}"),
    })
}

fn asks_to_expire(limit: LimitChange, threads: Option<usize>) -> Option<Asks> {
    let title = match limit {
        LimitChange::ArchivedDays(_) => format!("Expire threads {}?", said(limit)),
        _ => format!("Limit archived threads to {}?", said(limit)),
    };
    let counted = threads.map(|threads| formatting::count(threads as u64, "thread"));
    let which = counted.as_deref().unwrap_or(match limit {
        LimitChange::ArchivedDays(_) => "threads archived longer ago",
        _ => "the least recently used ones",
    });
    let (them, their) = match threads {
        Some(1) => ("it", "Its"),
        _ => ("them", "Their"),
    };
    let which = sentence(&format!("{which} will expire"));
    (threads != Some(0)).then(|| Asks {
        title,
        text: format!(
            "{which} You can still read {them}, but not continue {them}. {their} attachments, output and uncommitted changes are deleted for good."
        ),
        button: format!("Expire {}", counted.as_deref().unwrap_or("them")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{State, setting::Setting as _};

    fn rows(now: &SystemLimits) -> Vec<Row> {
        sections(now).into_iter().flat_map(|its| its.rows).collect()
    }

    fn row(now: &SystemLimits, id: &str) -> Row {
        rows(now).into_iter().find(|it| it.id == id).unwrap()
    }

    fn choices(now: &SystemLimits, id: &str) -> Vec<String> {
        let all = row(now, id).choices.into_iter();
        all.map(|it| it.words).collect()
    }

    #[test]
    fn each_shows_what_it_is_now() {
        let now: Vec<_> = rows(&SystemLimits::USUAL)
            .into_iter()
            .map(|it| it.now)
            .collect();
        let wanted = [
            "After 24 hours",
            "After 30 days idle",
            "After 1 hour idle",
            "30 days after archiving",
            "No limit",
            "Never",
            "After 1 day idle",
            "When disk is low",
            "6 per thread",
            "Up to 10 GB",
            "200 MB per computer",
            "Off",
            "Off",
        ];
        assert_eq!(now, wanted);
    }

    #[test]
    fn whats_set_now_is_among_the_choices_in_its_place() {
        let own = SystemLimits {
            hide_read_hours: Some(48),
            archived_days: Some(1),
            archived_bytes: Some(7 * GB),
            subthreads: 9,
            ..SystemLimits::USUAL
        };
        let hide_read = [
            "After 12 hours",
            "After 24 hours",
            "After 2 days",
            "After 3 days",
            "After 7 days",
            "Never",
        ];
        assert_eq!(choices(&own, "hide-read"), hide_read);
        let days = [
            "1 day after archiving",
            "7 days after archiving",
            "30 days after archiving",
            "90 days after archiving",
            "1 year after archiving",
            "Never",
        ];
        assert_eq!(choices(&own, "expires"), days);
        let sizes = [
            "5 GB on a device",
            "7 GB on a device",
            "10 GB on a device",
            "50 GB on a device",
            "Custom…",
            "No limit",
        ];
        assert_eq!(choices(&own, "archived-limit"), sizes);
        let completed = [
            "After 1 hour idle",
            "After 1 day idle",
            "After 7 days idle",
            "Like other threads",
        ];
        assert_eq!(choices(&own, "archives-completed"), completed);
        for row in rows(&own) {
            let on: Vec<_> = row.choices.iter().filter(|it| it.is_on).collect();
            assert!(matches!(&*on, [on] if on.words == row.now), "{}", row.id);
        }
    }

    #[test]
    fn every_choice_can_be_saved() {
        for its in rows(&SystemLimits::USUAL) {
            for choice in its.choices {
                let limit = match choice.pick {
                    Pick::Set(limit) => limit,
                    Pick::Custom(what) => what.read(&what.placeholder()).unwrap(),
                };
                let mut advanced = SystemLimits::USUAL;
                advanced.set(limit).unwrap();
                assert_eq!(row(&advanced, its.id).now, said(limit));
            }
        }
    }

    #[test]
    fn a_custom_size_is_read_however_its_typed() {
        let read = |typed| Sized::AppCache.read(typed);
        assert_eq!(read(" 1500 mb"), Ok(LimitChange::AppCacheBytes(1500 * MB)));
        for typed in ["lots", ""] {
            let why = read(typed).unwrap_err();
            assert_eq!(why, "That isn't a size, such as 500 MB.");
        }
    }

    #[test]
    fn only_what_expires_threads_sooner_is_counted_first() {
        let usual = SystemLimits::USUAL;
        let forever = SystemLimits {
            archived_days: None,
            archived_bytes: Some(5 * GB),
            ..usual
        };
        let counts = |now: &SystemLimits, days, bytes| {
            Some(CountExpiring {
                from_days: now.archived_days,
                from_bytes: now.archived_bytes,
                days,
                bytes,
                from_expired_days: None,
                expired_days: None,
            })
        };
        let days = |now, days| expires_sooner(now, LimitChange::ArchivedDays(days));
        assert_eq!(days(&usual, Some(7)), counts(&usual, Some(7), None));
        assert_eq!(
            days(&forever, Some(365)),
            counts(&forever, Some(365), Some(5 * GB))
        );
        for more in [Some(30), Some(90), None] {
            assert_eq!(days(&usual, more), None);
        }
        let size = |now, most| expires_sooner(now, LimitChange::ArchivedBytes(most));
        assert_eq!(
            size(&usual, Some(5 * GB)),
            counts(&usual, Some(30), Some(5 * GB))
        );
        assert_eq!(size(&forever, Some(GB)), counts(&forever, None, Some(GB)));
        for more in [Some(5 * GB), Some(9 * GB), None] {
            assert_eq!(size(&forever, more), None);
        }
        assert_eq!(expires_sooner(&usual, LimitChange::Subthreads(2)), None);

        let deletes = SystemLimits {
            expired_days: Some(90),
            ..usual
        };
        let goes = |now, days| expires_sooner(now, LimitChange::ExpiredDays(days));
        let sooner = goes(&deletes, Some(30)).unwrap();
        assert_eq!(sooner.from_expired_days, Some(90));
        assert_eq!((sooner.days, sooner.expired_days), (Some(30), Some(30)));
        assert!(goes(&usual, Some(365)).is_some());
        for more in [Some(90), Some(365), None] {
            assert_eq!(goes(&deletes, more), None);
        }
    }

    #[test]
    fn what_may_expire_threads_is_saved_only_if_nobody_else_changed_when() {
        let mut state = State::default();
        let (seen, week) = (state.advanced, LimitChange::ArchivedDays(Some(7)));
        let wanted = change(&seen, week);
        state.advanced.archived_days = None;
        assert!(wanted.apply(&mut state, 1).is_err());
        assert_eq!(state.advanced.archived_days, None);
        let more = change(&seen, LimitChange::ArchivedDays(Some(90)));
        assert!(more.apply(&mut state, 1).is_err(), "it was more there");
        let wanted = change(&state.advanced, week);
        wanted.apply(&mut state, 1).unwrap();
        wanted.apply(&mut state, 1).unwrap();
        assert_eq!(state.advanced.archived_days, Some(7));
        let never = change(&seen, LimitChange::ArchivedDays(None));
        never.apply(&mut state, 1).unwrap();
        assert_eq!(state.advanced.archived_days, None);

        let seen = state.advanced;
        let deletes = change(&seen, LimitChange::ExpiredDays(Some(90)));
        deletes.apply(&mut state, 1).unwrap();
        let sooner = change(&seen, LimitChange::ExpiredDays(Some(30)));
        let why = sooner.apply(&mut state, 1).unwrap_err().to_string();
        assert_eq!(why, "when threads expire or are deleted was just changed");
        assert_eq!(state.advanced.expired_days, Some(90));
    }

    #[test]
    fn it_asks_with_how_many_and_not_at_all_for_none() {
        let days = LimitChange::ArchivedDays(Some(7));
        let asks = asks_to_expire(days, Some(14)).unwrap();
        assert_eq!(asks.title, "Expire threads 7 days after archiving?");
        assert_eq!(
            asks.text,
            "14 threads will expire. You can still read them, but not continue them. Their attachments, output and uncommitted changes are deleted for good."
        );
        assert_eq!(asks.button, "Expire 14 threads");
        let one = asks_to_expire(days, Some(1)).unwrap();
        assert!(one.text.starts_with(
            "1 thread will expire. You can still read it, but not continue it. Its attachments"
        ));
        assert_eq!(asks_to_expire(days, Some(0)), None);
        let unknown = asks_to_expire(days, None).unwrap();
        let which = "Threads archived longer ago will expire.";
        assert!(unknown.text.starts_with(which));
        let size = asks_to_expire(LimitChange::ArchivedBytes(Some(5 * GB)), None).unwrap();
        assert_eq!(size.title, "Limit archived threads to 5 GB on a device?");
        assert!(
            size.text
                .starts_with("The least recently used ones will expire.")
        );
    }

    #[test]
    fn it_asks_before_conversations_go() {
        let days = LimitChange::ExpiredDays(Some(90));
        let asks = |threads| asks_to_go(days, threads);
        let some = asks(Some(12)).unwrap();
        assert_eq!(some.title, "Delete threads 90 days after expiring?");
        let text = "12 threads and their conversations will be deleted for good.";
        assert_eq!((&*some.text, &*some.button), (text, "Delete 12 threads"));
        let one = asks(Some(1)).unwrap();
        let text = "1 thread and its conversation will be deleted for good.";
        assert_eq!((&*one.text, &*one.button), (text, "Delete 1 thread"));
        let unknown = asks(None).unwrap();
        let text = "Threads expired longer ago and their conversations will be deleted for good.";
        assert_eq!((&*unknown.text, &*unknown.button), (text, "Delete them"));
        assert_eq!(asks(Some(0)), None);
    }
}
