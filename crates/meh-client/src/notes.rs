use meh_link::api::{Index, ThreadCommand};
use meh_proto::id::ThreadId;

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Stale { text: String, thread: ThreadId },
}

pub fn current(index: &Index, _now: u64) -> Option<Note> {
    stale(index)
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
            Self::Stale { text, .. } => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::event::Archived;

    const NOW: u64 = 1_797_300_000_000;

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
