use meh_link::api::{Report, There};
use meh_proto::{
    id::ThreadId,
    thread::{Summary, ThreadTarget},
};
use std::collections::BTreeMap;

type Threads = BTreeMap<ThreadId, (ThreadTarget, Summary)>;

pub struct Last {
    pub threads: Threads,
    pub there: BTreeMap<ThreadId, There>,
}

pub fn of(
    mut threads: Threads,
    mut there: BTreeMap<ThreadId, There>,
    at_once: Option<usize>,
) -> (Vec<Report>, Last) {
    let mut reports = vec![];
    while let Some(next) = at_once.and_then(|most| threads.keys().nth(most.max(1)).copied()) {
        let (more, their) = (threads.split_off(&next), there.split_off(&next));
        reports.push(Report::Threads {
            threads: std::mem::replace(&mut threads, more),
            there: std::mem::replace(&mut there, their),
        });
    }
    (reports, Last { threads, there })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::{ProfileId, ProjectId};

    fn summary() -> Summary {
        meh_testing::thread_summary("Fix race", ProfileId::made_at(1), 0)
    }

    #[test]
    fn every_thread_comes_once_and_with_its_folder() {
        let its = (ThreadTarget::Project(ProjectId::made_at(1)), summary());
        let all: Threads = (1..=5)
            .map(|at| (ThreadId::made_at(at), its.clone()))
            .collect();
        let folders: BTreeMap<_, _> = all.keys().map(|id| (*id, There::default())).collect();
        let sizes = |at_once| {
            let (reports, last) = of(all.clone(), folders.clone(), at_once);
            let parts = reports.into_iter().map(|report| match report {
                Report::Threads { threads, there } => (threads, there),
                other => panic!("{other:?}"),
            });
            let parts: Vec<_> = parts.chain([(last.threads, last.there)]).collect();
            let sizes: Vec<_> = parts.iter().map(|(threads, _)| threads.len()).collect();
            let same =
                |(threads, there): &(Threads, BTreeMap<_, _>)| threads.keys().eq(there.keys());
            assert!(parts.iter().all(same));
            let together: Threads = parts.into_iter().flat_map(|(threads, _)| threads).collect();
            assert_eq!(together, all);
            sizes
        };
        assert_eq!(sizes(None), [5]);
        assert_eq!(sizes(Some(5)), [5]);
        assert_eq!(sizes(Some(2)), [2, 2, 1]);
    }
}
