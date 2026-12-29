use super::{ClientState, Happened, What};
use meh_link::api::views::{OnScreen, WaitForViews};
use std::time::Duration;
use tokio::task::AbortHandle;

const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Waits {
    shown: Vec<(String, OnScreen)>,
    number: u64,
    task: Option<AbortHandle>,
}

pub struct Different {
    number: u64,
    which: Vec<usize>,
}

impl Waits {
    fn stops(&mut self) {
        self.shown.clear();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Drop for Waits {
    fn drop(&mut self) {
        self.stops();
    }
}

impl ClientState {
    pub(super) fn waits_for_whats_shown(&mut self) {
        let link = self.link.clone().filter(|_| self.is_online);
        let Some(link) = link.filter(|_| self.index.views.is_some()) else {
            return self.waits.stops();
        };
        let mut shown = self.queries.on_screen();
        shown.sort_by(|(one, _), (other, _)| one.cmp(other));
        if shown == self.waits.shown {
            return;
        }
        self.waits.stops();
        if shown.is_empty() {
            return;
        }
        self.waits.number += 1;
        let (number, happens) = (self.waits.number, self.happens.clone());
        let views = shown.iter().map(|(_, on_screen)| on_screen.clone());
        let asked = WaitForViews {
            views: views.collect(),
        };
        let waits = link.clone();
        self.waits.task = Some(link.starts(async move {
            let which = match waits.ask(asked).while_its_wanted().await {
                Ok(which) => which,
                Err(_) => {
                    tokio::time::sleep(TRIES_AGAIN_AFTER).await;
                    vec![]
                }
            };
            let _ = happens.send(Happened(What::Different(Different { number, which })));
        }));
        self.waits.shown = shown;
    }

    pub(super) fn are_different(&mut self, Different { number, which }: &Different) {
        if *number != self.waits.number {
            return;
        }
        let shown = std::mem::take(&mut self.waits.shown);
        let names = which.iter().filter_map(|at| shown.get(*at));
        let names: Vec<_> = names.map(|(name, _)| name.as_str()).collect();
        if !names.is_empty() {
            self.queries.is_different(&names);
        }
        self.asks_for_whats_shown();
    }
}
