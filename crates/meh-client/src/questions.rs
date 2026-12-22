use crate::sidebar::archiving_stops;
use meh_link::api::Index;
use meh_proto::id::ThreadId;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Serialize)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
}

pub fn before_archiving(index: &Index, thread: ThreadId) -> Option<Question> {
    let text = archiving_stops(index, thread)?;
    let listed = index.threads.get(&thread)?;
    Some(Question {
        title: format!("Archive “{}”?", listed.summary.title),
        text,
        button: "Stop and archive",
    })
}

pub fn before_archiving_each(index: &Index) -> BTreeMap<ThreadId, Question> {
    let busy = index.threads.iter().filter(|(_, it)| it.status.is_busy());
    let mut stopping = BTreeSet::new();
    for (busy, _) in busy {
        let mut next = Some(*busy);
        while let Some(thread) = next.filter(|thread| stopping.insert(*thread)) {
            next = index.threads.get(&thread).and_then(|it| it.summary.parent);
        }
    }
    let asks = stopping.into_iter();
    asks.filter_map(|thread| Some((thread, before_archiving(index, thread)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_testing::Pretend as _;

    #[test]
    fn archiving_asks_only_before_it_stops_something() {
        let mut bench = Bench::new();
        let race = bench.thread("Fix the race", |_| {});
        assert_eq!(before_archiving(&bench.index, race), None);
        let listed = bench.index.threads.get_mut(&race).unwrap();
        listed.changes(|s| s.pretend("running", true));
        let asks = Question {
            title: "Archive “Fix the race”?".into(),
            text: "It's running.".into(),
            button: "Stop and archive",
        };
        assert_eq!(before_archiving(&bench.index, race), Some(asks));
    }

    #[test]
    fn what_asks_is_what_runs_and_all_above_it() {
        let mut bench = Bench::new();
        let top = bench.thread("Clear the backlog", |_| {});
        let middle = bench.thread("Fix the race", |s| s.parent = Some(top));
        let runs = bench.thread("Find it", |s| s.parent = Some(middle));
        bench.thread("Write it down", |s| s.parent = Some(top));
        assert_eq!(before_archiving_each(&bench.index), BTreeMap::new());
        let listed = bench.index.threads.get_mut(&runs).unwrap();
        listed.changes(|s| s.pretend("running", true));
        let asks = before_archiving_each(&bench.index);
        let each = bench.index.threads.keys();
        let each = each.filter_map(|id| Some((*id, before_archiving(&bench.index, *id)?)));
        assert_eq!(asks, each.collect());
        assert_eq!(
            asks.into_keys().collect::<BTreeSet<_>>(),
            [top, middle, runs].into()
        );
    }
}
