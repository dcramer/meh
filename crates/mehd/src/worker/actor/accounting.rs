use super::Actor;
use crate::store::Local;
use meh_proto::{event::ModelChoice, usage_totals::UsageTotals};

impl Actor {
    pub(super) fn settle_forced_usage(&mut self, local: &mut Local) -> (ModelChoice, UsageTotals) {
        let (choice, usage) = local.accounting.finish_forced();
        if usage != UsageTotals::default() {
            local.counted.add(&usage);
            self.process.counts_from(local.counted.clone());
        }
        let choice = choice.unwrap_or_else(|| self.summary.choice.clone());
        (choice, usage)
    }
}
