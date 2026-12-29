use crate::thread_commands::ToThread;
use meh_link::api::{
    Index, Listed,
    threads::{ArchiveThread, KeepThread},
};
use meh_proto::id::ThreadId;

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Stale { text: String, thread: ThreadId },
}

pub fn current(index: &Index) -> Option<Note> {
    stale(index)
}

fn stale(index: &Index) -> Option<Note> {
    let mut threads = index.threads.iter();
    let is_stale = |listed: &Listed| listed.there.is_stale && listed.summary.archived.is_none();
    let (thread, listed) = threads.find(|(_, listed)| is_stale(listed))?;
    let thread = *thread;
    let text = format!(
        "“{}” has changes but no pull request, and hasn't moved in a week.",
        listed.summary.title
    );
    Some(Note::Stale { text, thread })
}

impl Note {
    pub fn choices(&self) -> Vec<(&'static str, ToThread)> {
        match *self {
            Self::Stale { thread, .. } => vec![
                ("Keep it", KeepThread { thread }.into()),
                ("Archive it", ArchiveThread { thread }.into()),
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

    #[test]
    fn a_stale_thread_is_asked_about_not_archived() {
        let mut bench = Bench::new();
        let thread = bench.thread("Try a new parser", |_| {});
        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.there.is_stale = true;
        let note = current(&bench.index).unwrap();
        assert!(note.text().starts_with("“Try a new parser” has changes"));
        assert_eq!(note.choices()[0], ("Keep it", KeepThread { thread }.into()));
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
        assert_eq!(current(&bench.index), None, "it was answered");
    }
}
