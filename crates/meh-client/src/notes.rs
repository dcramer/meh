use crate::{compose, words};
use meh_link::api::{Index, ThreadCommand};
use meh_proto::id::{DeviceId, ThreadId};

const SOON_MS: u64 = 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Restarting { text: String, device: DeviceId },
    Stale { text: String, thread: ThreadId },
}

pub fn current(index: &Index, now: u64) -> Option<Note> {
    restarting(index, now).or_else(|| stale(index))
}

fn restarting(index: &Index, now: u64) -> Option<Note> {
    let due = index
        .workers
        .iter()
        .filter(|(_, worker)| worker.online)
        .filter_map(|(id, worker)| {
            let update = worker.update.next.as_ref()?;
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

fn stale(index: &Index) -> Option<Note> {
    let mut stale = index
        .workers
        .values()
        .filter(|worker| worker.online)
        .flat_map(|worker| &worker.threads.stale);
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
            Self::Restarting { text, .. } | Self::Stale { text, .. } => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::api::NewVersion;
    use meh_proto::event::Archived;

    const NOW: u64 = 1_797_300_000_000;

    #[test]
    fn a_restart_that_wont_wait_is_told_an_hour_before() {
        let mut bench = Bench::new();
        let due = |bench: &mut Bench, by_ms| {
            let worker = bench.index.workers.get_mut(&bench.worker).unwrap();
            worker.update.next = Some(NewVersion {
                version: "0.4.3".into(),
                by_ms,
                ..NewVersion::default()
            });
        };
        due(&mut bench, Some(NOW + SOON_MS + 1));
        assert_eq!(current(&bench.index, NOW), None);
        due(&mut bench, None);
        assert_eq!(current(&bench.index, NOW), None);
        due(&mut bench, Some(NOW + SOON_MS));
        let note = current(&bench.index, NOW).unwrap();
        assert!(note.text().contains("restarts to update at"));
        assert!(matches!(note, Note::Restarting { device, .. } if device == bench.worker));
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(current(&bench.index, NOW), None);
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
            .threads
            .stale
            .insert(thread);
        let note = current(&bench.index, NOW).unwrap();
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
        assert_eq!(current(&bench.index, NOW), None, "it was answered");
        is_archived(&mut bench, None);
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(current(&bench.index, NOW), None, "it couldn't be told");
    }
}
