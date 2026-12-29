use super::{State, pulls::prs_of};
use crate::{View, now_ms};
use meh_link::api::threads::UsePanel;
use meh_proto::{
    id::DeviceId,
    pr::{PULL_REQUEST_PANEL, PrChange, PrId},
};
use serde::Deserialize as _;
use std::time::Duration;

const LASTS: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Click {
    pub(super) worker: DeviceId,
    pub(super) pr: PrId,
    pub(super) change: PrChange,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Clicks(Vec<(Click, u64)>);

impl Clicks {
    fn add(&mut self, click: Click, now: u64) {
        self.0.retain(|(_, until)| *until > now);
        self.0.push((click, now + LASTS.as_millis() as u64));
    }

    pub(super) fn take(&mut self, click: &Click, now: u64) -> bool {
        self.0.retain(|(_, until)| *until > now);
        let at = self.0.iter().position(|(its, _)| its == click);
        at.map(|at| self.0.remove(at)).is_some()
    }

    pub(super) fn went(&mut self, worker: DeviceId) {
        self.0.retain(|(click, _)| click.worker != worker);
    }
}

pub fn note_click(view: &mut View, worker: DeviceId, its: &UsePanel) {
    let listed = view.index().threads.get(&its.thread);
    let named = its.action.get("pr").map(PrId::deserialize);
    let pr = listed.and_then(|listed| match named {
        Some(named) => {
            let named = named.ok()?;
            let mut its = prs_of(&listed.summary);
            its.find(|(id, _)| *id == named).map(|(id, _)| id)
        }
        None => listed.summary.pr.as_ref()?.id(),
    });
    let is_its_panel = its.panel == PULL_REQUEST_PANEL;
    let change = is_its_panel.then(|| PrChange::deserialize(&its.action).ok());
    if let (Some(pr), Some(change)) = (pr, change.flatten()) {
        let clicks = &mut view.mine_mut::<State>().clicks;
        clicks.add(Click { worker, pr, change }, now_ms());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_counts_once_for_exactly_what_was_clicked_and_not_for_long() {
        let [one, another] = [1, 2].map(DeviceId::made_at);
        let click = |worker, number, change| Click {
            worker,
            pr: PrId::new("acme/api", number).unwrap(),
            change,
        };
        let merges = |commit: &str| PrChange::Merge {
            seen: Some(commit.into()),
        };
        let mut clicks = Clicks::default();
        let merge = click(one, 7, merges("a"));
        clicks.add(merge.clone(), 1_000);
        for other in [
            click(another, 7, merges("a")),
            click(one, 8, merges("a")),
            click(one, 7, merges("b")),
            click(one, 7, PrChange::Ready),
        ] {
            assert!(!clicks.take(&other, 1_000), "{other:?}");
        }
        assert!(clicks.take(&merge, 1_000));
        assert!(!clicks.take(&merge, 1_000), "it counts once");

        clicks.add(merge.clone(), 1_000);
        assert!(!clicks.take(&merge, 121_000), "it was too long ago");

        clicks.add(merge.clone(), 1_000);
        clicks.went(another);
        assert_eq!(clicks.0.len(), 1, "another device went");
        clicks.went(one);
        assert!(!clicks.take(&merge, 1_000), "its device went");
    }
}
