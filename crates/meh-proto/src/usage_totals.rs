use crate::event::{Response, Usage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Tally"))]
pub struct UsageTotals {
    #[serde(flatten)]
    pub all: Usage,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_model: BTreeMap<String, Usage>,
}

impl From<Usage> for UsageTotals {
    fn from(all: Usage) -> Self {
        Self {
            all,
            by_model: BTreeMap::new(),
        }
    }
}

impl From<Response> for UsageTotals {
    fn from(response: Response) -> Self {
        Self::from_response(&response)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelCoverage {
    pub tokens_match: bool,
    pub known_costs_match: bool,
    pub all_costs_known: bool,
}

impl UsageTotals {
    pub fn from_response(response: &Response) -> Self {
        let all = response.usage.unwrap_or_default();
        let by_model = response
            .model
            .clone()
            .into_iter()
            .map(|model| (model, all))
            .filter(|_| all.has_measurement());
        Self {
            all,
            by_model: by_model.collect(),
        }
    }

    pub fn add_response(&mut self, response: &Response) {
        self.add(&Self::from_response(response));
    }

    pub fn model_coverage(&self) -> ModelCoverage {
        let mut input = 0u128;
        let mut output = 0u128;
        let mut cache_read = 0u128;
        let mut cache_write = 0u128;
        let mut known_cost = 0u128;
        let mut priced_models = 0u128;
        let mut all_costs_known = !self.by_model.is_empty();
        for usage in self.by_model.values() {
            input += u128::from(usage.input);
            output += u128::from(usage.output);
            cache_read += u128::from(usage.cache_read);
            cache_write += u128::from(usage.cache_write);
            match usage.cost_micros {
                Some(cost) => {
                    priced_models += 1;
                    known_cost += u128::from(cost);
                }
                None => all_costs_known = false,
            }
        }
        let tokens_match = input == u128::from(self.all.input)
            && output == u128::from(self.all.output)
            && cache_read == u128::from(self.all.cache_read)
            && cache_write == u128::from(self.all.cache_write);
        let known_costs_match = match self.all.cost_micros {
            None => known_cost == 0,
            Some(all_cost) => {
                priced_models > 0 && known_cost.abs_diff(u128::from(all_cost)) <= priced_models
            }
        };
        ModelCoverage {
            tokens_match,
            known_costs_match,
            all_costs_known,
        }
    }

    pub fn knows_the_models(&self) -> bool {
        if self.by_model.is_empty() {
            return self.all == Usage::default();
        }
        let cov = self.model_coverage();
        cov.tokens_match && cov.known_costs_match
    }

    pub fn add(&mut self, more: &Self) {
        self.all.add(&more.all);
        for (model, usage) in &more.by_model {
            self.by_model.entry(model.clone()).or_default().add(usage);
        }
    }

    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        let all = self.all.since(&before.all);
        let models_known = if before.by_model.is_empty() {
            before.all == Usage::default()
        } else {
            before.model_coverage().tokens_match
        };
        if !models_known {
            return all.into();
        }
        let new = self.by_model.iter().map(|(model, usage)| {
            let before = before.by_model.get(model).copied().unwrap_or_default();
            (model.clone(), usage.since(&before))
        });
        let mut by_model: BTreeMap<_, _> = new
            .filter(|(_, usage)| {
                usage.total() > 0 || usage.cost_micros.is_some_and(|cost| cost > 0)
            })
            .collect();
        if by_model.len() == 1
            && all.cost_micros.is_some()
            && let Some((_, only)) = by_model.iter_mut().next()
            && only.cost_micros.is_none()
        {
            only.cost_micros = all.cost_micros;
        }
        Self { all, by_model }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(output: u64) -> Usage {
        Usage {
            output,
            ..Usage::default()
        }
    }

    fn tally(models: &[(&str, u64)]) -> UsageTotals {
        let by_model: BTreeMap<_, _> = models
            .iter()
            .map(|(model, used)| ((*model).to_owned(), output(*used)))
            .collect();
        UsageTotals {
            all: by_model.values().copied().sum(),
            by_model,
        }
    }

    #[test]
    fn what_was_used_since_is_known_for_each_model_that_was_used() {
        let before = tally(&[("big", 100), ("small", 5)]);
        let now = tally(&[("big", 130), ("small", 5), ("new", 2)]);
        let since = now.since(&before);
        assert_eq!(since, tally(&[("big", 30), ("new", 2)]));
        let mut added = before;
        added.add(&since);
        assert_eq!(added, now);
    }

    #[test]
    fn it_never_guesses_which_model_used_what() {
        let before = UsageTotals::from(output(100));
        let since = tally(&[("big", 130)]).since(&before);
        assert_eq!(since, UsageTotals::from(output(30)));
        assert!(!since.knows_the_models());
    }

    #[test]
    fn it_reads_and_writes_what_was_there_before_models_were_known() {
        let old = r#"{"input":1,"output":2,"cache_read":3,"cache_write":4}"#;
        let tally: UsageTotals = serde_json::from_str(old).unwrap();
        assert_eq!(tally.all.total(), 10);
        assert_eq!(serde_json::to_string(&tally).unwrap(), old);
    }

    #[test]
    fn a_cost_only_response_keeps_its_model() {
        let response = Response {
            model: Some("big".into()),
            usage: Some(Usage {
                cost_micros: Some(5),
                ..Usage::default()
            }),
            ..Response::default()
        };
        let tally = UsageTotals::from_response(&response);
        assert_eq!(tally.all.cost_micros, Some(5));
        assert_eq!(tally.by_model.get("big").copied(), Some(tally.all));
        assert!(tally.knows_the_models());
    }

    #[test]
    fn model_coverage_checks_every_bucket_and_known_costs() {
        let usage = |input, output, cost| Usage {
            input,
            output,
            cost_micros: cost,
            ..Usage::default()
        };
        let good = UsageTotals {
            all: usage(3, 4, Some(3)),
            by_model: BTreeMap::from([
                ("a".into(), usage(1, 2, Some(3))),
                ("b".into(), usage(2, 2, None)),
            ]),
        };
        assert_eq!(
            good.model_coverage(),
            ModelCoverage {
                tokens_match: true,
                known_costs_match: true,
                all_costs_known: false,
            }
        );
        assert!(good.knows_the_models());

        let tokens_wrong = UsageTotals {
            by_model: BTreeMap::from([("a".into(), usage(1, 2, Some(5)))]),
            ..good.clone()
        };
        assert!(!tokens_wrong.model_coverage().tokens_match);
        assert!(!tokens_wrong.knows_the_models());

        let cost_missing = UsageTotals {
            all: usage(3, 4, Some(5)),
            by_model: BTreeMap::from([
                ("a".into(), usage(1, 2, None)),
                ("b".into(), usage(2, 2, None)),
            ]),
        };
        let cov = cost_missing.model_coverage();
        assert!(cov.tokens_match);
        assert!(!cov.known_costs_match);
        assert!(!cov.all_costs_known);
        assert!(!cost_missing.knows_the_models());

        let cost_wrong = UsageTotals {
            all: usage(3, 4, Some(8)),
            by_model: BTreeMap::from([
                ("a".into(), usage(1, 2, Some(4))),
                ("b".into(), usage(2, 2, Some(0))),
            ]),
        };
        assert!(!cost_wrong.model_coverage().known_costs_match);

        let no_cost = UsageTotals {
            all: usage(3, 4, None),
            by_model: BTreeMap::from([("a".into(), usage(3, 4, None))]),
        };
        assert_eq!(
            no_cost.model_coverage(),
            ModelCoverage {
                tokens_match: true,
                known_costs_match: true,
                all_costs_known: false,
            }
        );
        assert!(no_cost.knows_the_models());

        let unexpected_cost = UsageTotals {
            all: usage(3, 4, None),
            by_model: BTreeMap::from([("a".into(), usage(3, 4, Some(1)))]),
        };
        assert!(!unexpected_cost.model_coverage().known_costs_match);
        assert!(!unexpected_cost.knows_the_models());

        let all_costs_known = UsageTotals {
            all: usage(3, 4, Some(5)),
            by_model: BTreeMap::from([
                ("a".into(), usage(1, 2, Some(3))),
                ("b".into(), usage(2, 2, Some(2))),
            ]),
        };
        assert!(all_costs_known.model_coverage().all_costs_known);
        assert!(all_costs_known.knows_the_models());
    }

    #[test]
    fn rounded_model_costs_allow_one_microdollar_per_model() {
        let cost = |cost_micros| Usage {
            cost_micros: Some(cost_micros),
            ..Usage::default()
        };
        let tally = UsageTotals {
            all: cost(3),
            by_model: BTreeMap::from([("a".into(), cost(1)), ("b".into(), cost(1))]),
        };
        assert!(tally.model_coverage().known_costs_match);
        assert!(tally.knows_the_models());
    }

    #[test]
    fn matching_model_tokens_do_not_overflow() {
        let total = UsageTotals {
            all: Usage {
                input: u64::MAX,
                ..Usage::default()
            },
            by_model: BTreeMap::from([
                (
                    "a".into(),
                    Usage {
                        input: u64::MAX,
                        ..Usage::default()
                    },
                ),
                (
                    "b".into(),
                    Usage {
                        input: 1,
                        ..Usage::default()
                    },
                ),
            ]),
        };
        assert!(!total.model_coverage().tokens_match);
        assert!(!total.knows_the_models());
    }
}
