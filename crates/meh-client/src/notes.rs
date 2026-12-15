//! The quiet notes above the sidebar: what was archived yesterday (R6), and threads
//! meh would rather ask about (R5).

use crate::words;
use meh_link::api::{Index, ThreadCommand};
use meh_proto::{event::Archived, id::ThreadId};

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// "Archived 4 merged threads yesterday."
    Archived {
        text: String,
        threads: Vec<ThreadId>,
        day: String,
    },
    /// Changes, no pull request, and nothing new for a week.
    Stale { text: String, thread: ThreadId },
}

/// The one to show now, if any. `seen` is the day whose note was already dismissed.
pub fn current(index: &Index, seen: Option<&str>, now: u64) -> Option<Note> {
    archived(index, now)
        .filter(|(day, _)| seen != Some(day))
        .map(|(_, note)| note)
        .or_else(|| stale(index))
}

fn archived(index: &Index, now: u64) -> Option<(String, Note)> {
    let today = words::start_of_day(now);
    let yesterday = words::start_of_day(today - 1);
    let day = words::local(yesterday).date().to_string();
    let mut threads = vec![];
    let mut merged = 0;
    for (&id, listed) in &index.threads {
        let summary = &listed.summary;
        let was_yesterday = summary
            .archived_at_ms
            .is_some_and(|at| (yesterday..today).contains(&at));
        // Subthreads come back with their parent, so counting them would only confuse.
        let by_itself = matches!(
            summary.archived,
            Some(Archived::Merged | Archived::Closed | Archived::Empty)
        );
        if was_yesterday && by_itself {
            threads.push(id);
            merged += u64::from(summary.archived == Some(Archived::Merged));
        }
    }
    let total = threads.len() as u64;
    if total == 0 {
        return None;
    }
    let what = if merged == total {
        words::count(total, "merged thread")
    } else {
        words::count(total, "thread")
    };
    let text = format!("Archived {what} yesterday.");
    Some((day.clone(), Note::Archived { text, threads, day }))
}

fn stale(index: &Index) -> Option<Note> {
    let mut stale = index
        .workers
        .values()
        .filter(|worker| worker.online)
        .flat_map(|worker| &worker.stale);
    let (thread, listed) = stale.find_map(|id| Some((*id, index.threads.get(id)?)))?;
    let text = format!(
        "“{}” has changes but no pull request, and nothing new for a week.",
        listed.summary.title
    );
    Some(Note::Stale { text, thread })
}

impl Note {
    /// The buttons, each with what it does to which threads.
    pub fn choices(&self) -> Vec<(&'static str, Vec<(ThreadId, ThreadCommand)>)> {
        match self {
            Self::Archived { threads, .. } => {
                vec![(
                    "Undo",
                    threads
                        .iter()
                        .map(|id| (*id, ThreadCommand::Restore))
                        .collect(),
                )]
            }
            Self::Stale { thread, .. } => vec![
                ("Keep it", vec![(*thread, ThreadCommand::Keep)]),
                ("Archive it", vec![(*thread, ThreadCommand::Archive)]),
            ],
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Archived { text, .. } | Self::Stale { text, .. } => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sidebar::tests::Bench, words::DAY_MS};

    const NOW: u64 = 1_797_300_000_000;

    #[test]
    fn yesterdays_archiving_is_told_once_and_can_be_undone() {
        let mut bench = Bench::new();
        let yesterday = words::start_of_day(NOW) - 1000;
        let mut archive = |why, at| {
            bench.thread("t", |s| {
                (s.archived, s.archived_at_ms) = (Some(why), Some(at))
            })
        };
        let merged = archive(Archived::Merged, yesterday);
        archive(Archived::ByHand, yesterday);
        archive(Archived::WithParent, yesterday);
        archive(Archived::Merged, NOW);
        archive(Archived::Merged, yesterday - 2 * DAY_MS);
        let note = current(&bench.index, None, NOW).unwrap();
        assert_eq!(note.text(), "Archived 1 merged thread yesterday.");
        assert_eq!(
            note.choices(),
            [("Undo", vec![(merged, ThreadCommand::Restore)])]
        );
        let Note::Archived { day, .. } = note else {
            panic!()
        };
        assert_eq!(current(&bench.index, Some(&day), NOW), None);
        assert_eq!(
            current(&bench.index, Some(&day), NOW + 7 * DAY_MS),
            None,
            "nothing new to say"
        );
    }

    #[test]
    fn mixed_reasons_are_just_threads() {
        let mut bench = Bench::new();
        let yesterday = words::start_of_day(NOW) - 1000;
        for why in [Archived::Merged, Archived::Empty] {
            bench.thread("t", |s| {
                (s.archived, s.archived_at_ms) = (Some(why), Some(yesterday))
            });
        }
        assert_eq!(
            current(&bench.index, None, NOW).unwrap().text(),
            "Archived 2 threads yesterday."
        );
    }

    #[test]
    fn a_stale_thread_is_asked_about_not_archived() {
        let mut bench = Bench::new();
        let thread = bench.thread("Try a new parser", |_| {});
        bench
            .index
            .workers
            .get_mut(&bench.worker)
            .unwrap()
            .stale
            .insert(thread);
        let note = current(&bench.index, None, NOW).unwrap();
        assert!(note.text().starts_with("“Try a new parser” has changes"));
        assert_eq!(
            note.choices()[0],
            ("Keep it", vec![(thread, ThreadCommand::Keep)])
        );
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(
            current(&bench.index, None, NOW),
            None,
            "it couldn't be told"
        );
    }
}
