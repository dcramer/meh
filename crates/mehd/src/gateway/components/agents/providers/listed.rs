use super::super::{LONGEST_DESCRIPTION, LONGEST_NAME, MOST_EFFORTS, is_usable, words};
use meh_link::api::provider_keys::{ListedModel, Price};
use meh_proto::extension::Provider;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;

const MOST: usize = 2000;

#[derive(Deserialize)]
struct Said {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    endpoints: Option<Vec<String>>,
    #[serde(default)]
    supported_parameters: Option<Vec<String>>,
    #[serde(default)]
    architecture: Option<Architecture>,
    #[serde(default)]
    reasoning: Option<Reasoning>,
    #[serde(default)]
    pricing: Option<Pricing>,
    #[serde(default)]
    created: Option<u64>,
    #[serde(default)]
    context_length: Option<u64>,
}

#[derive(Deserialize)]
struct Pricing {
    #[serde(default)]
    prompt: Value,
    #[serde(default)]
    completion: Value,
}

#[derive(Deserialize)]
struct Architecture {
    #[serde(default)]
    output_modalities: Option<Vec<String>>,
    #[serde(default)]
    input_modalities: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
struct Reasoning {
    #[serde(default)]
    supported_efforts: Option<Vec<String>>,
    #[serde(default)]
    default_effort: Option<String>,
}

pub(super) fn read(provider: &Provider, answer: &Value) -> Vec<ListedModel> {
    let all = answer.get("data").and_then(Value::as_array);
    let all = all.into_iter().flatten();
    let all = all.filter_map(|its| Said::deserialize(its).ok());
    all.filter_map(|its| its.for_an_agent(provider))
        .take(MOST)
        .collect()
}

impl Pricing {
    fn read(&self) -> Option<Price> {
        Some(Price {
            micros_in: per_million(&self.prompt)?,
            micros_out: per_million(&self.completion)?,
        })
    }
}

fn per_million(usd_a_token: &Value) -> Option<u64> {
    let usd = usd_a_token.as_f64();
    let usd = usd.or_else(|| usd_a_token.as_str()?.parse().ok())?;
    let micros = (usd * 1e12).round();
    (0.0..1e15).contains(&micros).then_some(micros as u64)
}

impl Said {
    fn for_an_agent(self, provider: &Provider) -> Option<ListedModel> {
        if !is_usable(&self.id) {
            return None;
        }
        let has = |all: &Option<Vec<String>>, what: &str| {
            all.as_ref()
                .is_none_or(|all| all.iter().any(|its| its == what))
        };
        let (writes, reads) = self.architecture.map_or((None, None), |its| {
            (its.output_modalities, its.input_modalities)
        });
        if !has(&self.supported_parameters, "tools") || !has(&writes, "text") {
            return None;
        }
        let apis = provider.apis.iter();
        let apis = apis.filter(|(api, place)| {
            let path = format!("{}{}", place.path(), api.path());
            has(&self.endpoints, &path)
        });
        let apis: BTreeSet<_> = apis.map(|(api, _)| *api).collect();
        if apis.is_empty() {
            return None;
        }
        let maker = self.id.split_once('/').map(|(maker, _)| maker.to_owned());
        let name = self.name.unwrap_or_else(|| self.id.clone());
        let (made_by, name) = match name.split_once(": ") {
            Some((made_by, name)) => (Some(words(made_by, LONGEST_NAME)), name),
            None => (None, &*name),
        };
        let reasoning = self.reasoning.unwrap_or_default();
        let efforts = reasoning.supported_efforts.unwrap_or_default();
        let efforts = efforts.into_iter().filter(|its| is_usable(its));
        let efforts: Vec<_> = efforts.take(MOST_EFFORTS).collect();
        let description = self.description.unwrap_or_default();
        Some(ListedModel {
            name: words(name, LONGEST_NAME),
            id: self.id,
            description: words(&description, LONGEST_DESCRIPTION),
            maker,
            made_by,
            default_effort: reasoning.default_effort.filter(|its| efforts.contains(its)),
            efforts,
            apis,
            price: self.pricing.and_then(|its| its.read()),
            context: self.context_length,
            sees_images: reads.is_some_and(|all| all.iter().any(|its| its == "image")),
            came_ms: self.created.map(|seconds| seconds.saturating_mul(1000)),
        })
    }
}
