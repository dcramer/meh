use super::{Core, prs::pr_of};
use crate::panels::pull_request::change_in;
use meh_link::api::ForThread;
use meh_proto::{
    id::{DeviceId, ThreadId},
    pr::{PrChange, PrId},
};
use std::time::Duration;

const LASTS: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Debug, PartialEq)]
struct Click {
    worker: DeviceId,
    pr: PrId,
    change: PrChange,
}

#[derive(Default)]
pub struct Clicks(Vec<(Click, u64)>);

impl Clicks {
    fn add(&mut self, click: Click, now: u64) {
        self.0.retain(|(_, until)| *until > now);
        self.0.push((click, now + LASTS.as_millis() as u64));
    }

    fn take(&mut self, click: &Click, now: u64) -> bool {
        self.0.retain(|(_, until)| *until > now);
        let at = self.0.iter().position(|(its, _)| its == click);
        at.map(|at| self.0.remove(at)).is_some()
    }
}

impl Core {
    pub(super) fn note_click(
        &mut self,
        worker: DeviceId,
        thread: ThreadId,
        command: &ForThread,
        now: u64,
    ) {
        let ForThread::Panel(its) = command else {
            return;
        };
        let listed = self.index.threads.get(&thread);
        let pr = listed.and_then(|listed| pr_of(&listed.summary));
        if let (Some(pr), Some(change)) = (pr, change_in(&its.panel, &its.action)) {
            self.clicks.add(Click { worker, pr, change }, now);
        }
    }

    pub(super) fn was_clicked(
        &mut self,
        worker: DeviceId,
        pr: &PrId,
        change: &PrChange,
        now: u64,
    ) -> bool {
        let (pr, change) = (pr.clone(), change.clone());
        self.clicks.take(&Click { worker, pr, change }, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_counts_once_for_exactly_what_was_clicked_and_not_for_long() {
        let click = |worker, number, change| Click {
            worker: DeviceId::made_at(worker),
            pr: PrId::new("acme/api", number).unwrap(),
            change,
        };
        let mut clicks = Clicks::default();
        let merge = click(1, 7, PrChange::Merge);
        clicks.add(merge.clone(), 1_000);
        for other in [
            click(2, 7, PrChange::Merge),
            click(1, 8, PrChange::Merge),
            click(1, 7, PrChange::Approve),
        ] {
            assert!(!clicks.take(&other, 1_000), "{other:?}");
        }
        assert!(clicks.take(&merge, 1_000));
        assert!(!clicks.take(&merge, 1_000), "it counts once");

        clicks.add(merge.clone(), 1_000);
        assert!(!clicks.take(&merge, 121_000), "it was too long ago");
    }
}
