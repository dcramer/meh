use meh_proto::{
    event::{ModelChoice, Response},
    usage_totals::UsageTotals,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct TurnAccounting {
    pub choice: Option<ModelChoice>,
    pub observed: UsageTotals,
    pub carried: UsageTotals,
}

impl TurnAccounting {
    pub fn is_empty(&self) -> bool {
        self.choice.is_none()
            && self.observed == UsageTotals::default()
            && self.carried == UsageTotals::default()
    }

    pub fn begin(&mut self, choice: ModelChoice) {
        self.choice = Some(choice);
        if self.carried == UsageTotals::default() {
            self.observed = UsageTotals::default();
        }
    }

    pub fn observe(&mut self, response: &Response) {
        self.observed.add_response(response);
    }

    pub fn interrupted(&mut self) {
        let observed = std::mem::take(&mut self.observed);
        self.carried.add(&observed);
    }

    pub fn finish_forced(&mut self) -> (Option<ModelChoice>, UsageTotals) {
        let mut usage = std::mem::take(&mut self.carried);
        usage.add(&std::mem::take(&mut self.observed));
        let choice = self.choice.take();
        (choice, usage)
    }

    pub fn finish_reported(
        &mut self,
        reported: &UsageTotals,
        includes_carried: bool,
    ) -> (Option<ModelChoice>, UsageTotals) {
        let total = if includes_carried {
            reported.clone()
        } else {
            let mut total = std::mem::take(&mut self.carried);
            total.add(reported);
            total
        };
        self.observed = UsageTotals::default();
        self.carried = UsageTotals::default();
        (self.choice.take(), total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Usage;

    fn choice(model: &str) -> ModelChoice {
        ModelChoice {
            model: model.into(),
            effort: None,
        }
    }

    fn response(output: u64) -> Response {
        Response {
            model: Some("big".into()),
            usage: Some(Usage {
                output,
                ..Usage::default()
            }),
            ..Response::default()
        }
    }

    fn usage(output: u64) -> UsageTotals {
        UsageTotals::from(Usage {
            output,
            ..Usage::default()
        })
    }

    #[test]
    fn begin_captures_the_choice_and_keeps_observations_clean() {
        let mut accounting = TurnAccounting::default();
        accounting.begin(choice("a"));
        assert_eq!(accounting.choice, Some(choice("a")));
        assert_eq!(accounting.observed, UsageTotals::default());
        assert_eq!(accounting.carried, UsageTotals::default());
        assert!(!accounting.is_empty());
    }

    #[test]
    fn observe_accumulates_responses_for_the_attempt() {
        let mut accounting = TurnAccounting::default();
        accounting.observe(&response(3));
        accounting.observe(&response(4));
        assert_eq!(accounting.observed.all.output, 7);
        assert_eq!(accounting.observed.by_model["big"].output, 7);
    }

    #[test]
    fn interrupted_carries_observed_usage_into_the_next_attempt() {
        let mut accounting = TurnAccounting::default();
        accounting.begin(choice("a"));
        accounting.observe(&response(3));
        accounting.interrupted();
        assert_eq!(accounting.observed, UsageTotals::default());
        assert_eq!(accounting.carried.all.output, 3);
        accounting.begin(choice("b"));
        accounting.observe(&response(4));
        assert_eq!(accounting.choice, Some(choice("b")));
        assert_eq!(accounting.carried.all.output, 3);
        assert_eq!(accounting.observed.all.output, 4);
    }

    #[test]
    fn finish_forced_settles_carried_and_observed_and_clears_it_all() {
        let mut accounting = TurnAccounting::default();
        accounting.begin(choice("a"));
        accounting.observe(&response(3));
        accounting.interrupted();
        accounting.begin(choice("b"));
        accounting.observe(&response(4));
        let (captured, settled) = accounting.finish_forced();
        assert_eq!(captured, Some(choice("b")));
        assert_eq!(settled.all.output, 7);
        assert_eq!(accounting, TurnAccounting::default());
        assert!(accounting.is_empty());
    }

    #[test]
    fn finish_reported_adds_carried_usage_for_an_incremental_harness() {
        let mut accounting = TurnAccounting::default();
        accounting.begin(choice("a"));
        accounting.observe(&response(3));
        accounting.interrupted();
        accounting.begin(choice("b"));
        accounting.observe(&response(4));
        let reported = usage(4);
        let (captured, settled) = accounting.finish_reported(&reported, false);
        assert_eq!(captured, Some(choice("b")));
        assert_eq!(settled.all.output, 7);
        assert_eq!(reported.all.output, 4);
        assert_eq!(accounting, TurnAccounting::default());
    }

    #[test]
    fn finish_reported_keeps_cumulative_usage_without_double_counting() {
        let mut accounting = TurnAccounting::default();
        accounting.begin(choice("a"));
        accounting.observe(&response(3));
        accounting.interrupted();
        accounting.begin(choice("b"));
        accounting.observe(&response(4));
        let reported = usage(7);
        let (captured, settled) = accounting.finish_reported(&reported, true);
        assert_eq!(captured, Some(choice("b")));
        assert_eq!(settled.all.output, 7);
        assert_eq!(reported.all.output, 7);
        assert_eq!(accounting, TurnAccounting::default());
    }
}
