use crate::{compose, words};
use meh_link::api::{Index, ThreadCommand};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};

const SOON_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Restarting {
        text: String,
        device: DeviceId,
    },
    Archived {
        text: String,
        threads: Vec<ThreadId>,
        day: String,
    },
    Stale {
        text: String,
        thread: ThreadId,
    },
}

pub fn current(index: &Index, seen: Option<&str>, now: u64) -> Option<Note> {
    let archived = || {
        let (day, note) = archived(index, now)?;
        (seen != Some(&day)).then_some(note)
    };
    restarting(index, now)
        .or_else(archived)
        .or_else(|| stale(index))
}

fn restarting(index: &Index, now: u64) -> Option<Note> {
    let due = index
        .workers
        .iter()
        .filter(|(_, worker)| worker.online)
        .filter_map(|(id, worker)| {
            let update = worker.update.as_ref()?;
            Some((update.by_ms?, *id))
        });
    let (by, device) = due.min()?;
    if by > now + SOON_MS {
        return None;
    }
    let name = compose::name(index, device);
    let text = format!(
        "{name} restarts to update at {}, whether its agents are done or not.",
        words::when(by, now)
    );
    Some(Note::Restarting { text, device })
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
    let (thread, listed) = stale.find_map(|id| {
        let listed = index.threads.get(id)?;
        (listed.summary.archived.is_none()).then_some((*id, listed))
    })?;
    let text = format!(
        "“{}” has changes but no pull request, and hasn't moved in a week.",
        listed.summary.title
    );
    Some(Note::Stale { text, thread })
}

impl Note {
    pub fn choices(&self) -> Vec<(&'static str, Vec<(ThreadId, ThreadCommand)>)> {
        match self {
            Self::Restarting { .. } => vec![],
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
                (
                    "Archive it",
                    vec![(
                        *thread,
                        ThreadCommand::Archive {
                            drop_folders: vec![],
                        },
                    )],
                ),
            ],
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Restarting { text, .. }
            | Self::Archived { text, .. }
            | Self::Stale { text, .. } => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sidebar::tests::Bench, words::DAY_MS};
    use meh_link::api::NewVersion;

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
    fn a_restart_that_wont_wait_is_told_an_hour_before() {
        let mut bench = Bench::new();
        let due = |bench: &mut Bench, by_ms| {
            let worker = bench.index.workers.get_mut(&bench.worker).unwrap();
            worker.update = Some(NewVersion {
                version: "0.4.3".into(),
                by_ms,
                problem: None,
                was_sent: false,
                sum: String::new(),
            });
        };
        due(&mut bench, Some(NOW + SOON_MS + 1));
        assert_eq!(current(&bench.index, None, NOW), None);
        due(&mut bench, None);
        assert_eq!(current(&bench.index, None, NOW), None);
        due(&mut bench, Some(NOW + SOON_MS));
        let note = current(&bench.index, None, NOW).unwrap();
        assert!(note.text().contains("restarts to update at"));
        assert!(matches!(note, Note::Restarting { device, .. } if device == bench.worker));
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(current(&bench.index, None, NOW), None);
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
        let is_archived = |bench: &mut Bench, why| {
            bench
                .index
                .threads
                .get_mut(&thread)
                .unwrap()
                .summary
                .archived = why;
        };
        is_archived(&mut bench, Some(Archived::ByHand));
        assert_eq!(current(&bench.index, None, NOW), None, "it was answered");
        is_archived(&mut bench, None);
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(
            current(&bench.index, None, NOW),
            None,
            "it couldn't be told"
        );
    }
}
