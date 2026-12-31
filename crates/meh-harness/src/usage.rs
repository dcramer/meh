use crate::Output;
use meh_proto::{
    event::{EventKind, Response, TurnEnd},
    usage_totals::UsageTotals,
};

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
}
