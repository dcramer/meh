use crate::Output;
use meh_proto::{
    event::{EventKind, Response, TurnEnd, Usage},
    usage_totals::UsageTotals,
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnUsage {
    observed: UsageTotals,
}

impl TurnUsage {
    pub fn record(&mut self, response: &Response) {
        self.observed.add_response(response);
    }

    pub fn add_totals(&mut self, usage: &UsageTotals) {
        self.observed.add(usage);
    }

    pub fn observed(&self) -> &UsageTotals {
        &self.observed
    }

    pub fn finish(
        self,
        reported: Option<UsageTotals>,
        counted: Option<UsageTotals>,
    ) -> FinishedUsage {
        let usage = reported.unwrap_or(self.observed);
        FinishedUsage { usage, counted }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FinishedUsage {
    pub usage: UsageTotals,
    pub counted: Option<UsageTotals>,
}

impl FinishedUsage {
    pub fn into_output(self, end: TurnEnd) -> Output {
        match self.counted {
            Some(counted) => Output::TurnFinished {
                end,
                usage: Box::new(self.usage),
                counted: Box::new(counted),
            },
            None => Output::Event(EventKind::turn_finished(end, self.usage)),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionCheckpoint(pub UsageTotals);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportQuality {
    Complete,
    Partial,
    Missing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageDelta {
    pub usage: UsageTotals,
    pub checkpoint: Option<SessionCheckpoint>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CumulativeUsage {
    baseline: UsageTotals,
}

impl CumulativeUsage {
    pub fn new(baseline: SessionCheckpoint) -> Self {
        Self {
            baseline: baseline.0,
        }
    }

    pub fn baseline(&self) -> &UsageTotals {
        &self.baseline
    }

    pub fn reset(&mut self) {
        self.baseline = UsageTotals::default();
    }

    pub fn reconcile(&mut self, reported: UsageTotals, quality: ReportQuality) -> UsageDelta {
        if quality == ReportQuality::Missing || is_empty(&reported) {
            return UsageDelta::default();
        }

        let before = &self.baseline;
        let missing_cost = before.all.cost_micros.is_some_and(|cost| {
            reported.all.cost_micros.is_none() || (cost > 0 && reported.all.cost_micros == Some(0))
        });
        let missing_tokens = before.all.has_tokens() && !reported.all.has_tokens();

        if quality == ReportQuality::Complete && !missing_cost && !missing_tokens {
            let usage = diff(&reported, before);
            self.baseline = reported.clone();
            return UsageDelta {
                usage,
                checkpoint: Some(SessionCheckpoint(reported)),
            };
        }

        let usage = diff(&reported, before);
        self.baseline = merged(before, &reported);
        UsageDelta {
            usage,
            checkpoint: None,
        }
    }
}

fn is_empty(usage: &UsageTotals) -> bool {
    !usage.all.has_measurement()
        && usage
            .by_model
            .values()
            .all(|usage| !usage.has_measurement())
}

fn diff(after: &UsageTotals, before: &UsageTotals) -> UsageTotals {
    let all = diff_usage(&after.all, &before.all);
    let by_model = if before.knows_the_models() {
        after
            .by_model
            .iter()
            .filter_map(|(model, usage)| {
                let prior = before.by_model.get(model).copied().unwrap_or_default();
                let delta = diff_usage(usage, &prior);
                delta.has_measurement().then(|| (model.clone(), delta))
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    UsageTotals { all, by_model }
}

fn diff_usage(after: &Usage, before: &Usage) -> Usage {
    let cost_micros = match (after.cost_micros, before.cost_micros) {
        (None, _) => None,
        (Some(_), None) if before.has_tokens() => None,
        (Some(after_cost), None) => Some(after_cost),
        (Some(after_cost), Some(before_cost)) => Some(after_cost.saturating_sub(before_cost)),
    };
    Usage {
        input: after.input.saturating_sub(before.input),
        output: after.output.saturating_sub(before.output),
        cache_read: after.cache_read.saturating_sub(before.cache_read),
        cache_write: after.cache_write.saturating_sub(before.cache_write),
        cost_micros,
    }
}

fn merge_usage(before: &Usage, after: &Usage) -> Usage {
    Usage {
        input: before.input.max(after.input),
        output: before.output.max(after.output),
        cache_read: before.cache_read.max(after.cache_read),
        cache_write: before.cache_write.max(after.cache_write),
        cost_micros: match (before.cost_micros, after.cost_micros) {
            (Some(before_cost), Some(after_cost)) => Some(before_cost.max(after_cost)),
            (Some(before_cost), None) => Some(before_cost),
            (None, Some(after_cost)) => Some(after_cost),
            (None, None) => None,
        },
    }
}

fn merged(before: &UsageTotals, after: &UsageTotals) -> UsageTotals {
    let all = merge_usage(&before.all, &after.all);
    let mut by_model = before.by_model.clone();
    for (model, usage) in &after.by_model {
        match by_model.get_mut(model) {
            Some(existing) => *existing = merge_usage(existing, usage),
            None => {
                by_model.insert(model.clone(), *usage);
            }
        }
    }
    UsageTotals { all, by_model }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::{Response, Usage};

    fn response(model: &str, usage: Usage) -> Response {
        Response {
            model: Some(model.into()),
            usage: Some(usage),
            ..Response::default()
        }
    }

    fn tokens(input: u64, output: u64) -> Usage {
        Usage {
            input,
            output,
            ..Usage::default()
        }
    }

    fn with_cost(mut usage: Usage, cost: u64) -> Usage {
        usage.cost_micros = Some(cost);
        usage
    }

    #[test]
    fn a_turn_records_each_response_until_it_ends() {
        let mut turn = TurnUsage::default();
        turn.record(&response("big", tokens(3, 2)));
        turn.record(&response(
            "small",
            with_cost(
                Usage {
                    cost_micros: Some(50),
                    ..tokens(0, 0)
                },
                50,
            ),
        ));
        assert_eq!(turn.observed().all.total(), 5);
        assert_eq!(turn.observed().all.cost_micros, Some(50));
        assert_eq!(turn.observed().by_model.len(), 2);

        let finished = turn.clone().finish(None, None);
        assert_eq!(finished.usage, *turn.observed());
        assert_eq!(finished.counted, None);
        let mut counted = UsageTotals::from(tokens(10, 0));
        counted.add(&finished.usage);
        assert!(matches!(
            finished.into_output(TurnEnd::Finished),
            Output::Event(EventKind::TurnFinished { .. })
        ));
        let finished = turn.finish(Some(UsageTotals::from(tokens(4, 1))), Some(counted.clone()));
        assert_eq!(finished.usage, UsageTotals::from(tokens(4, 1)));
        assert_eq!(
            finished.into_output(TurnEnd::Finished),
            Output::TurnFinished {
                end: TurnEnd::Finished,
                usage: Box::new(UsageTotals::from(tokens(4, 1))),
                counted: Box::new(counted),
            }
        );
    }

    #[test]
    fn complete_reports_move_the_checkpoint_and_report_the_difference() {
        let baseline = UsageTotals {
            all: with_cost(tokens(100, 20), 500),
            by_model: BTreeMap::from([("big".into(), with_cost(tokens(100, 20), 500))]),
        };
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline.clone()));
        assert_eq!(cumulative.baseline(), &baseline);

        let now = UsageTotals {
            all: with_cost(tokens(150, 30), 800),
            by_model: BTreeMap::from([("big".into(), with_cost(tokens(150, 30), 800))]),
        };
        let delta = cumulative.reconcile(now.clone(), ReportQuality::Complete);
        assert_eq!(
            delta.usage,
            UsageTotals {
                all: with_cost(tokens(50, 10), 300),
                by_model: BTreeMap::from([("big".into(), with_cost(tokens(50, 10), 300))]),
            }
        );
        assert_eq!(delta.checkpoint, Some(SessionCheckpoint(now.clone())));
        assert_eq!(cumulative.baseline(), &now);

        cumulative.reset();
        assert_eq!(cumulative.baseline(), &UsageTotals::default());
    }

    #[test]
    fn partial_and_missing_reports_never_lower_the_baseline() {
        let baseline = UsageTotals::from(with_cost(tokens(100, 20), 500));
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline.clone()));

        let lower = UsageTotals::from(with_cost(tokens(40, 5), 100));
        let delta = cumulative.reconcile(lower, ReportQuality::Partial);
        assert_eq!(delta.usage, UsageTotals::from(with_cost(tokens(0, 0), 0)));
        assert_eq!(delta.checkpoint, None);
        assert_eq!(cumulative.baseline(), &baseline);

        let partial_more = UsageTotals::from(with_cost(tokens(120, 20), 500));
        let delta = cumulative.reconcile(partial_more, ReportQuality::Partial);
        assert_eq!(delta.usage, UsageTotals::from(with_cost(tokens(20, 0), 0)));
        assert_eq!(delta.checkpoint, None);
        assert_eq!(
            cumulative.baseline(),
            &UsageTotals::from(with_cost(tokens(120, 20), 500))
        );

        let before_missing = cumulative.baseline().clone();
        let delta = cumulative.reconcile(
            UsageTotals::from(with_cost(tokens(500, 500), 5000)),
            ReportQuality::Missing,
        );
        assert_eq!(delta, UsageDelta::default());
        assert_eq!(cumulative.baseline(), &before_missing);
    }

    #[test]
    fn a_report_without_cost_keeps_the_known_cost_baseline() {
        let baseline = UsageTotals::from(with_cost(tokens(100, 20), 500));
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline));

        let no_cost = UsageTotals::from(tokens(150, 25));
        let delta = cumulative.reconcile(no_cost, ReportQuality::Complete);
        assert_eq!(
            delta.usage,
            UsageTotals::from(tokens(50, 5)),
            "the cost stays unknown in this report"
        );
        assert_eq!(delta.checkpoint, None);
        assert_eq!(
            cumulative.baseline(),
            &UsageTotals::from(with_cost(tokens(150, 25), 500))
        );

        let zero_cost = UsageTotals::from(with_cost(tokens(160, 30), 0));
        let delta = cumulative.reconcile(zero_cost, ReportQuality::Complete);
        assert_eq!(delta.usage, UsageTotals::from(with_cost(tokens(10, 5), 0)));
        assert_eq!(delta.checkpoint, None);
        assert_eq!(
            cumulative.baseline(),
            &UsageTotals::from(with_cost(tokens(160, 30), 500))
        );
    }

    #[test]
    fn a_complete_counter_that_decreases_resynchronises_without_dumping_usage() {
        let baseline = UsageTotals::from(with_cost(tokens(140, 20), 1400));
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline));

        let reset_to = UsageTotals::from(with_cost(tokens(5, 1), 50));
        let delta = cumulative.reconcile(reset_to.clone(), ReportQuality::Complete);
        assert_eq!(delta.usage, UsageTotals::from(with_cost(tokens(0, 0), 0)));
        assert_eq!(delta.checkpoint, Some(SessionCheckpoint(reset_to.clone())));
        assert_eq!(cumulative.baseline(), &reset_to);

        let next = UsageTotals::from(with_cost(tokens(9, 2), 90));
        let delta = cumulative.reconcile(next.clone(), ReportQuality::Complete);
        assert_eq!(delta.usage, UsageTotals::from(with_cost(tokens(4, 1), 40)));
        assert_eq!(delta.checkpoint, Some(SessionCheckpoint(next)));
    }

    #[test]
    fn cost_only_deltas_are_preserved_even_in_partial_reports() {
        let baseline = UsageTotals::from(with_cost(tokens(100, 20), 500));
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline));

        let higher_cost = UsageTotals::from(with_cost(tokens(50, 5), 800));
        let delta = cumulative.reconcile(higher_cost, ReportQuality::Partial);
        assert_eq!(delta.usage, UsageTotals::from(with_cost(tokens(0, 0), 300)));
        assert_eq!(delta.checkpoint, None);
        assert_eq!(
            cumulative.baseline(),
            &UsageTotals::from(with_cost(tokens(100, 20), 800))
        );
    }

    #[test]
    fn a_known_cost_appearing_after_unpriced_tokens_does_not_invent_a_delta() {
        let baseline = UsageTotals::from(tokens(100, 20));
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline));

        let priced = UsageTotals::from(with_cost(tokens(150, 30), 900));
        let delta = cumulative.reconcile(priced.clone(), ReportQuality::Complete);
        assert_eq!(delta.usage, UsageTotals::from(tokens(50, 10)));
        assert_eq!(delta.usage.all.cost_micros, None);
        assert_eq!(delta.checkpoint, Some(SessionCheckpoint(priced.clone())));
        assert_eq!(cumulative.baseline(), &priced);

        let next = UsageTotals::from(with_cost(tokens(175, 35), 1000));
        let delta = cumulative.reconcile(next.clone(), ReportQuality::Complete);
        assert_eq!(
            delta.usage,
            UsageTotals::from(with_cost(tokens(25, 5), 100))
        );
        assert_eq!(delta.checkpoint, Some(SessionCheckpoint(next)));
    }

    #[test]
    fn a_known_cost_appearing_in_a_partial_report_is_kept_for_the_next_delta() {
        let baseline = UsageTotals::from(tokens(100, 20));
        let mut cumulative = CumulativeUsage::new(SessionCheckpoint(baseline));

        let priced = UsageTotals::from(with_cost(tokens(150, 30), 900));
        let delta = cumulative.reconcile(priced.clone(), ReportQuality::Partial);
        assert_eq!(delta.usage, UsageTotals::from(tokens(50, 10)));
        assert_eq!(delta.usage.all.cost_micros, None);
        assert_eq!(delta.checkpoint, None);
        assert_eq!(cumulative.baseline(), &priced);

        let next = UsageTotals::from(with_cost(tokens(175, 35), 1000));
        let delta = cumulative.reconcile(next.clone(), ReportQuality::Complete);
        assert_eq!(
            delta.usage,
            UsageTotals::from(with_cost(tokens(25, 5), 100))
        );
        assert_eq!(delta.checkpoint, Some(SessionCheckpoint(next)));
    }
}
