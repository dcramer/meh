use crate::{
    questions::Question,
    size_field::{Size, SizeField},
    words,
};
use meh_link::{
    shared::advanced::{Advanced, Limit, TemporaryLimit},
    size::{GB, MB},
};

const FINISHED_DAYS: [u32; 3] = [1, 3, 7];
const UNUSED_DAYS: [u32; 3] = [7, 30, 90];
const ARCHIVED_DAYS: [u32; 4] = [7, 30, 90, 365];
const TURNS_ALONE: [u32; 4] = [3, 8, 16, 32];
const SUBTHREADS: [u32; 5] = [2, 4, 6, 12, 24];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub words: String,
    pub limit: Limit,
    pub is_on: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sized {
    Temporary,
    Archived,
    AppCache,
    Parcel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Among(Vec<Choice>),
    Typed(Sized),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub now: String,
    pub pick: Pick,
}

impl Row {
    fn among(
        [id, name, detail]: [&'static str; 3],
        now: Limit,
        all: impl IntoIterator<Item = Limit>,
    ) -> Self {
        let choice = |limit| Choice {
            words: said(limit),
            limit,
            is_on: limit == now,
        };
        Self {
            id,
            name,
            detail,
            now: said(now),
            pick: Pick::Among(all.into_iter().map(choice).collect()),
        }
    }

    fn typed([id, name, detail]: [&'static str; 3], now: Limit, what: Sized) -> Self {
        Self {
            id,
            name,
            detail,
            now: said(now),
            pick: Pick::Typed(what),
        }
    }
}

fn said(limit: Limit) -> String {
    match limit {
        Limit::Temporary(most) => size_of(most).words(),
        Limit::ArchivedBytes(most) => most.map_or(Size::NoLimit, Size::Bytes).words(),
        Limit::AppCacheBytes(bytes) | Limit::ParcelBytes(bytes) => Size::Bytes(bytes).words(),
        Limit::FinishedDays(None) => "Until archived".to_owned(),
        Limit::UnusedDays(None) => "Never".to_owned(),
        Limit::ArchivedDays(None) => "Forever".to_owned(),
        Limit::ArchivedDays(Some(365)) => "1 year".to_owned(),
        Limit::FinishedDays(Some(days))
        | Limit::UnusedDays(Some(days))
        | Limit::ArchivedDays(Some(days)) => words::count(u64::from(days), "day"),
        Limit::TurnsAlone(most) | Limit::Subthreads(most) => most.to_string(),
    }
}

fn size_of(most: TemporaryLimit) -> Size {
    match most {
        TemporaryLimit::Automatic => Size::Automatic,
        TemporaryLimit::Unlimited => Size::NoLimit,
        TemporaryLimit::Bytes(bytes) => Size::Bytes(bytes),
    }
}

impl Sized {
    pub fn field(self) -> SizeField {
        let usual = Advanced::USUAL;
        match self {
            Self::Temporary => SizeField {
                usual: Size::Automatic,
                also: &[Size::Automatic, Size::NoLimit],
                example: 200 * GB,
            },
            Self::Archived => SizeField {
                usual: Size::NoLimit,
                also: &[Size::NoLimit],
                example: 5 * GB,
            },
            Self::AppCache => SizeField {
                usual: Size::Bytes(usual.app_cache_bytes),
                also: &[],
                example: 500 * MB,
            },
            Self::Parcel => SizeField {
                usual: Size::Bytes(usual.parcel_bytes),
                also: &[],
                example: 50 * GB,
            },
        }
    }

    pub fn now(self, now: &Advanced) -> Size {
        match self {
            Self::Temporary => size_of(now.temporary),
            Self::Archived => now.archived_bytes.map_or(Size::NoLimit, Size::Bytes),
            Self::AppCache => Size::Bytes(now.app_cache_bytes),
            Self::Parcel => Size::Bytes(now.parcel_bytes),
        }
    }

    pub fn limit(self, size: Size) -> Limit {
        let bytes = match size {
            Size::Bytes(bytes) => Some(bytes),
            Size::Automatic | Size::NoLimit => None,
        };
        match self {
            Self::Temporary => Limit::Temporary(match size {
                Size::Automatic => TemporaryLimit::Automatic,
                Size::NoLimit => TemporaryLimit::Unlimited,
                Size::Bytes(bytes) => TemporaryLimit::Bytes(bytes),
            }),
            Self::Archived => Limit::ArchivedBytes(bytes),
            Self::AppCache => {
                Limit::AppCacheBytes(bytes.unwrap_or(Advanced::USUAL.app_cache_bytes))
            }
            Self::Parcel => Limit::ParcelBytes(bytes.unwrap_or(Advanced::USUAL.parcel_bytes)),
        }
    }
}

fn among<T: Ord + Copy>(usual: &[T], now: Option<T>) -> Vec<T> {
    let mut all: Vec<_> = usual.iter().copied().chain(now).collect();
    all.sort_unstable();
    all.dedup();
    all
}

pub fn storage(now: &Advanced) -> [Row; 6] {
    let about_finished = match now.finished_days {
        Some(_) => {
            "After this long without use, a finished thread's worktree goes, and what extensions made for it, such as a simulator. Your next message brings the worktree back, without files git ignores."
        }
        None => {
            "A finished thread keeps its worktree, and what extensions made for it, until you archive it or the limit below is reached."
        }
    };
    let about_limit = match now.temporary {
        TemporaryLimit::Automatic => {
            "Counts all of it on each device. When a disk is low, or past a size you type, archived threads' goes first, then finished ones', least recently used first."
        }
        TemporaryLimit::Bytes(_) => {
            "The most on each device. Past it, archived threads' goes first, then finished ones', least recently used first."
        }
        TemporaryLimit::Unlimited => {
            "Nothing goes sooner, even when the disk is full. Or type a size, or Automatic."
        }
    };
    let about_archived = match now.archived_bytes {
        None => {
            "Type a size, and past it the least recently used go first, one whole thread at a time."
        }
        Some(_) => {
            "The most on each device. Past it, the least recently used go first, one whole thread at a time."
        }
    };
    let days = among(&ARCHIVED_DAYS, now.archived_days).into_iter();
    let days = days.map(Some).chain([None]);
    let unused = among(&UNUSED_DAYS, now.unused_days).into_iter();
    let unused = unused.map(Some).chain([None]);
    let finished = among(&FINISHED_DAYS, now.finished_days).into_iter();
    let finished = finished.map(Some).chain([None]);
    [
        Row::among(
            ["temporary-work", "Keep temporary work", about_finished],
            Limit::FinishedDays(now.finished_days),
            finished.map(Limit::FinishedDays),
        ),
        Row::typed(
            ["temporary-limit", "Temporary work limit", about_limit],
            Limit::Temporary(now.temporary),
            Sized::Temporary,
        ),
        Row::among(
            [
                "unused-threads",
                "Archive unused threads",
                "After this long without use. Pinned and unread ones stay, and those with an open pull request.",
            ],
            Limit::UnusedDays(now.unused_days),
            unused.map(Limit::UnusedDays),
        ),
        Row::among(
            [
                "archived-work",
                "Keep archived work",
                "Output, pictures and uncommitted changes. After this, only the conversation and unmerged branches stay.",
            ],
            Limit::ArchivedDays(now.archived_days),
            days.map(Limit::ArchivedDays),
        ),
        Row::typed(
            ["archived-limit", "Archived work limit", about_archived],
            Limit::ArchivedBytes(now.archived_bytes),
            Sized::Archived,
        ),
        Row::typed(
            [
                "app-cache",
                "App cache limit",
                "Threads and pictures you've seen, so they open at once in the desktop app.",
            ],
            Limit::AppCacheBytes(now.app_cache_bytes),
            Sized::AppCache,
        ),
    ]
}

pub fn agents(now: &Advanced) -> [Row; 3] {
    let turns = among(&TURNS_ALONE, Some(now.turns_alone)).into_iter();
    let subthreads = among(&SUBTHREADS, Some(now.subthreads)).into_iter();
    [
        Row::among(
            [
                "turns-alone",
                "Turns without you",
                "How many a thread takes in a row before it waits for you.",
            ],
            Limit::TurnsAlone(now.turns_alone),
            turns.map(Limit::TurnsAlone),
        ),
        Row::among(
            [
                "subthreads",
                "Subthreads at once",
                "How many a thread can have running.",
            ],
            Limit::Subthreads(now.subthreads),
            subthreads.map(Limit::Subthreads),
        ),
        Row::typed(
            [
                "parcel-size",
                "Files between devices",
                "The most an agent can send with one message.",
            ],
            Limit::ParcelBytes(now.parcel_bytes),
            Sized::Parcel,
        ),
    ]
}

pub fn asks_first(now: &Advanced, limit: Limit) -> Option<Question> {
    match limit {
        Limit::ArchivedDays(Some(days)) if now.archived_days.is_none_or(|now| days < now) => {
            Some(Question {
                title: format!("Keep archived work for only {}?", said(limit)),
                text: "Output, pictures and uncommitted changes of threads archived longer ago are deleted for good.".to_owned(),
                button: "Delete them",
            })
        }
        Limit::ArchivedBytes(Some(most)) if now.archived_bytes.is_none_or(|now| most < now) => {
            Some(Question {
                title: format!("Keep at most {} of archived work?", said(limit)),
                text: "Past that, each device deletes the output, pictures and uncommitted changes of its least recently used archived threads for good.".to_owned(),
                button: "Set limit",
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(row: &Row) -> Vec<&str> {
        match &row.pick {
            Pick::Among(all) => all.iter().map(|it| &*it.words).collect(),
            Pick::Typed(_) => vec![],
        }
    }

    fn rows(now: &Advanced) -> Vec<Row> {
        storage(now).into_iter().chain(agents(now)).collect()
    }

    #[test]
    fn each_shows_what_it_is_now() {
        let now: Vec<_> = rows(&Advanced::USUAL)
            .into_iter()
            .map(|it| it.now)
            .collect();
        let wanted = [
            "1 day",
            "Automatic",
            "30 days",
            "30 days",
            "No limit",
            "200 MB",
            "8",
            "6",
            "10 GB",
        ];
        assert_eq!(now, wanted);
        let days = ["7 days", "30 days", "90 days", "1 year", "Forever"];
        assert_eq!(choices(&storage(&Advanced::USUAL)[3]), days);
        let own = Advanced {
            subthreads: 9,
            ..Advanced::USUAL
        };
        let numbers = ["2", "4", "6", "9", "12", "24"];
        assert_eq!(choices(&agents(&own)[1]), numbers);
    }

    #[test]
    fn every_choice_can_be_saved() {
        for row in rows(&Advanced::USUAL) {
            let Pick::Among(all) = row.pick else { continue };
            for choice in all {
                let mut advanced = Advanced::USUAL;
                advanced.set(choice.limit).unwrap();
                let now = rows(&advanced);
                let its = now.iter().find(|it| it.id == row.id).unwrap();
                assert_eq!(its.now, choice.words);
            }
        }
    }

    #[test]
    fn every_size_can_be_saved_and_left_empty_its_the_usual_one() {
        for what in [
            Sized::Temporary,
            Sized::Archived,
            Sized::AppCache,
            Sized::Parcel,
        ] {
            let field = what.field();
            let mut advanced = Advanced::USUAL;
            for size in [Size::Bytes(field.example)].iter().chain(field.also) {
                advanced.set(what.limit(*size)).unwrap();
                assert_eq!(what.now(&advanced), *size, "{what:?}");
            }
            let usual = what.limit(field.read("").unwrap());
            advanced.set(usual).unwrap();
            assert_eq!(advanced, Advanced::USUAL, "{what:?}");
        }
    }

    #[test]
    fn only_keeping_less_archived_work_asks_first() {
        let usual = Advanced::USUAL;
        let forever = Advanced {
            archived_days: None,
            archived_bytes: Some(5 * GB),
            ..usual
        };
        let days = |now, days| asks_first(now, Limit::ArchivedDays(days));
        let title = days(&usual, Some(7)).unwrap().title;
        assert_eq!(title, "Keep archived work for only 7 days?");
        assert!(days(&forever, Some(365)).is_some());
        for more in [Some(30), Some(90), None] {
            assert_eq!(days(&usual, more), None);
        }
        let size = |now, most| asks_first(now, Limit::ArchivedBytes(most));
        let title = size(&usual, Some(5 * GB)).unwrap().title;
        assert_eq!(title, "Keep at most 5 GB of archived work?");
        assert!(size(&forever, Some(GB)).is_some());
        for more in [Some(5 * GB), Some(9 * GB), None] {
            assert_eq!(size(&forever, more), None);
        }
        assert_eq!(asks_first(&usual, Limit::Subthreads(2)), None);
    }
}
