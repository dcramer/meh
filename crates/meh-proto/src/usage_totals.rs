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
    fn from(Response { model, usage, .. }: Response) -> Self {
        let all = usage.unwrap_or_default();
        let by_model = model.into_iter().map(|model| (model, all));
        Self {
            all,
            by_model: by_model.filter(|_| all.total() > 0).collect(),
        }
    }
}

impl UsageTotals {
    pub fn knows_the_models(&self) -> bool {
        self.by_model.values().map(Usage::total).sum::<u64>() == self.all.total()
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
        if !before.knows_the_models() {
            return all.into();
        }
        let new = self.by_model.iter().map(|(model, usage)| {
            let before = before.by_model.get(model).copied().unwrap_or_default();
            (model.clone(), usage.since(&before))
        });
        Self {
            all,
            by_model: new
                .filter(|(_, usage)| {
                    usage.total() > 0 || usage.cost_micros.is_some_and(|cost| cost > 0)
                })
                .collect(),
        }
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
}
