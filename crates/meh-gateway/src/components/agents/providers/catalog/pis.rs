use super::{FOR_A_CONVERSATION, LONGEST_NAME, each_once, is_a_picture, is_usable, micros, words};
use meh_link::api::provider_keys::{ListedModel, Price};
use meh_proto::extension::{Api, Provider};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

const UNLESS_REFUSED: [&str; 4] = ["minimal", "low", "medium", "high"];
const IF_NAMED: [&str; 2] = ["xhigh", "max"];
const TRAINS: &str = "(trains on data)";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Said {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    lab: Option<String>,
    #[serde(default)]
    reasoning: bool,
    #[serde(default)]
    thinking_level_map: Option<BTreeMap<String, Option<String>>>,
    #[serde(default)]
    input: Vec<String>,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    max_tokens: Option<u64>,
    #[serde(default)]
    cost: Option<Value>,
    #[serde(default)]
    data_policy: Option<DataPolicy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataPolicy {
    #[serde(default)]
    used_for_training: bool,
}

pub(super) fn read(provider: &Provider, all: &[Value]) -> Vec<ListedModel> {
    if !provider.apis.contains_key(&Api::PiMessages) {
        return vec![];
    }
    let all = all.iter().filter_map(|its| Said::deserialize(its).ok());
    let all = all.filter(Said::is_for_a_conversation);
    each_once(all.map(Said::for_an_agent))
}

fn rate(value: &Value) -> Option<f64> {
    let rate = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    rate.is_finite().then_some(rate)
}

fn price(cost: &Value) -> Option<Price> {
    let cost = cost.as_object()?;
    Some(Price {
        micros_in: micros(rate(cost.get("input")?)?)?,
        micros_out: micros(rate(cost.get("output")?)?)?,
    })
}

impl Said {
    fn is_for_a_conversation(&self) -> bool {
        let kind = self.kind.as_deref();
        kind.is_none_or(|kind| FOR_A_CONVERSATION.contains(&kind))
            && self.enabled != Some(false)
            && is_usable(&self.id)
    }

    fn always_thinks(&self) -> bool {
        let levels = self.thinking_level_map.as_ref();
        self.reasoning && levels.and_then(|its| its.get("off")) == Some(&None)
    }

    fn efforts(&self) -> Vec<String> {
        if !self.reasoning {
            return vec![];
        }
        let said = |level: &str| self.thinking_level_map.as_ref()?.get(level);
        let usual = UNLESS_REFUSED.into_iter();
        let usual = usual.filter(|level| said(level) != Some(&None));
        let named = IF_NAMED.into_iter();
        let named = named.filter(|level| matches!(said(level), Some(Some(_))));
        usual.chain(named).map(str::to_owned).collect()
    }

    fn for_an_agent(self) -> ListedModel {
        let says_it_trains = self.name.contains(TRAINS);
        let policy = self.data_policy.as_ref();
        ListedModel {
            efforts: self.efforts(),
            always_thinks: self.always_thinks(),
            name: words(&self.name.replace(TRAINS, ""), LONGEST_NAME),
            made_by: self.lab.as_ref().map(|lab| words(lab, LONGEST_NAME)),
            apis: [Api::PiMessages].into(),
            price: self.cost.as_ref().and_then(price),
            context: self.context_window.filter(|&tokens| tokens > 0),
            longest_answer: self.max_tokens.filter(|tokens| *tokens > 0),
            sees_images: self.input.iter().any(|its| is_a_picture(its)),
            trains: policy.is_some_and(|its| its.used_for_training) || says_it_trains,
            id: self.id,
            ..ListedModel::default()
        }
    }
}
