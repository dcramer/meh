mod pis;

use super::super::{LONGEST_DESCRIPTION, LONGEST_NAME, MOST_EFFORTS, is_usable, words};
use jiff::{civil::Date, tz::TimeZone};
use meh_link::api::provider_keys::{ListedModel, Price};
use meh_proto::extension::{Api, Place, Provider};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MOST: usize = 2000;
const FOR_A_CONVERSATION: [&str; 2] = ["chat", "language"];
const ANSWERS_LATER: &str = "-batch";
const THINKS_OFF: [&str; 2] = ["none", "instant"];
const USD: f64 = 1e6;
const TOKENS: f64 = 1e6;

#[derive(Deserialize)]
struct Said {
    id: String,
    #[serde(default)]
    canonical_id: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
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
    modalities: Option<Modalities>,
    #[serde(default)]
    capabilities: Option<Capabilities>,
    #[serde(default)]
    api: Option<BTreeMap<String, ItsApi>>,
    #[serde(default)]
    reasoning: Option<Reasoning>,
    #[serde(default)]
    reasoning_options: Option<Vec<ReasoningOption>>,
    #[serde(default)]
    pricing: Option<Pricing>,
    #[serde(default)]
    created: Option<u64>,
    #[serde(default)]
    released: Option<u64>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    deprecated_at: Option<u64>,
    #[serde(default)]
    context_length: Option<u64>,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    max_output_tokens: Option<u64>,
    #[serde(default)]
    max_tokens: Option<u64>,
    #[serde(default)]
    top_provider: Option<Serves>,
    #[serde(default)]
    limit: Option<Limit>,
    #[serde(default, rename = "go")]
    terms: Option<Terms>,
}

#[derive(Deserialize)]
struct Pricing {
    #[serde(default, alias = "input")]
    prompt: Value,
    #[serde(default, alias = "output")]
    completion: Value,
}

#[derive(Deserialize)]
struct Modalities {
    output: Option<Vec<String>>,
    input: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Capabilities {
    tools: Option<Tools>,
    reasoning: Option<Thinks>,
}

#[derive(Deserialize)]
struct Tools {
    supported: Option<bool>,
}

#[derive(Default, Deserialize)]
struct Thinks {
    effort: Option<Vec<String>>,
    default: Option<ByDefault>,
}

#[derive(Deserialize)]
struct ByDefault {
    #[serde(default)]
    value: Value,
}

#[derive(Deserialize)]
struct ItsApi {
    base_url: String,
}

#[derive(Deserialize)]
struct ReasoningOption {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    values: Vec<String>,
}

#[derive(Deserialize)]
struct Limit {
    context: Option<u64>,
    output: Option<u64>,
}

#[derive(Deserialize)]
struct Serves {
    max_completion_tokens: Option<u64>,
    context_length: Option<u64>,
}

#[derive(Deserialize)]
struct Terms {
    #[serde(default)]
    training: bool,
}

#[derive(Deserialize)]
struct Architecture {
    output_modalities: Option<Vec<String>>,
    input_modalities: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
struct Reasoning {
    supported_efforts: Option<Vec<String>>,
    default_effort: Option<String>,
    mandatory: Option<bool>,
}

pub(super) fn read(provider: &Provider, answer: &Value, now_ms: u64) -> Vec<ListedModel> {
    if let Some(all) = answer.get("models").and_then(Value::as_array) {
        return pis::read(provider, all);
    }
    let all = answer.get("data").and_then(Value::as_array);
    let all = all.into_iter().flatten();
    let all = all.filter_map(|its| Said::deserialize(its).ok());
    let all = all
        .filter(|its| its.is_for_a_conversation(now_ms))
        .filter_map(|its| its.for_an_agent(provider));
    each_once(all)
}

fn each_once(all: impl Iterator<Item = ListedModel>) -> Vec<ListedModel> {
    let mut known = BTreeSet::new();
    let all = all.filter(|its| known.insert(its.id.clone()));
    let named = all.map(|its| match its.name.is_empty() {
        true => ListedModel {
            name: words(&its.id, LONGEST_NAME),
            ..its
        },
        false => its,
    });
    named.take(MOST).collect()
}

impl Pricing {
    fn read(&self) -> Option<Price> {
        Some(Price {
            micros_in: per_million(&self.prompt)?,
            micros_out: per_million(&self.completion)?,
        })
    }
}

fn first_positive(values: impl IntoIterator<Item = Option<u64>>) -> Option<u64> {
    values.into_iter().flatten().find(|&value| value > 0)
}

fn is_a_picture(kind: &str) -> bool {
    kind == "image" || kind.starts_with("image/")
}

fn per_million(usd_a_token: &Value) -> Option<u64> {
    let usd = usd_a_token.as_f64();
    let usd = usd.or_else(|| usd_a_token.as_str()?.parse().ok())?;
    micros(usd * TOKENS)
}

fn micros(usd: f64) -> Option<u64> {
    let micros = (usd * USD).round();
    (0.0..1e15).contains(&micros).then_some(micros as u64)
}

fn named(api: Api) -> &'static str {
    match api {
        Api::Messages => "messages",
        Api::Responses => "responses",
        Api::ChatCompletions => "chat-completions",
        Api::Gemini => "generate-content",
        Api::PiMessages => "pi-messages",
    }
}

fn is_there(api: Api, place: &Place, said: &str) -> bool {
    let said = match api {
        Api::Messages => said.strip_suffix("/v1").unwrap_or(said),
        Api::Responses | Api::ChatCompletions | Api::Gemini | Api::PiMessages => said,
    };
    said == place.url()
}

fn day_ms(day: &str) -> Option<u64> {
    let day: Date = day.parse().ok()?;
    let at = TimeZone::UTC.to_timestamp(day.at(0, 0, 0, 0)).ok()?;
    at.as_millisecond().try_into().ok()
}

impl Said {
    fn is_for_a_conversation(&self, now_ms: u64) -> bool {
        let kind = self.kind.as_deref();
        kind.is_none_or(|kind| FOR_A_CONVERSATION.contains(&kind))
            && !self.id.ends_with(ANSWERS_LATER)
            && self.deprecated_at.is_none_or(|at| at > now_ms)
    }

    fn came_ms(&self) -> Option<u64> {
        let day = self.release_date.as_deref().and_then(day_ms);
        let seconds = self.released.or(self.created);
        day.or(seconds.map(|seconds| seconds.saturating_mul(1000)))
    }

    fn efforts(&mut self) -> (Vec<String>, Option<String>) {
        let reasoning = self.reasoning.take().unwrap_or_default();
        let options = self.reasoning_options.take().into_iter().flatten();
        let mut options = options.filter(|its| its.kind == "effort");
        let capable = self.capabilities.as_mut();
        let thinks = capable.and_then(|its| its.reasoning.take());
        let thinks = thinks.unwrap_or_default();
        let all = reasoning.supported_efforts.or(thinks.effort);
        let all = all.or_else(|| options.next().map(|its| its.values));
        let all = all.into_iter().flatten().filter(|its| is_usable(its));
        let all = all.filter(|its| !THINKS_OFF.contains(&&**its));
        let all: Vec<_> = all.take(MOST_EFFORTS).collect();
        let by_default = thinks.default;
        let by_default = by_default.and_then(|its| its.value.as_str().map(str::to_owned));
        let by_default = reasoning.default_effort.or(by_default);
        let by_default = by_default.filter(|its| all.contains(its));
        (all, by_default)
    }

    fn for_an_agent(mut self, provider: &Provider) -> Option<ListedModel> {
        if !is_usable(&self.id) {
            return None;
        }
        let has = |all: &Option<Vec<String>>, what: &str| {
            all.as_ref()
                .is_none_or(|all| all.iter().any(|its| its == what))
        };
        let reasoning = self.reasoning.as_ref();
        let always_thinks = reasoning.is_some_and(|its| its.mandatory == Some(true));
        let (efforts, default_effort) = self.efforts();
        let came_ms = self.came_ms();
        let (writes, reads) = match (self.architecture, self.modalities) {
            (Some(its), _) => (its.output_modalities, its.input_modalities),
            (None, Some(its)) => (its.output, its.input),
            (None, None) => (None, None),
        };
        let tools = self.capabilities.and_then(|its| its.tools);
        let has_none = tools.is_some_and(|its| its.supported == Some(false));
        if has_none || !has(&self.supported_parameters, "tools") || !has(&writes, "text") {
            return None;
        }
        let apis = provider.apis.iter();
        let apis = apis.filter(|(api, place)| {
            let path = format!("{}{}", place.path(), api.path());
            let its_own = self.api.as_ref();
            let is_its_own = its_own.is_none_or(|all| {
                let its = all.get(named(**api));
                its.is_some_and(|its| is_there(**api, place, &its.base_url))
            });
            is_its_own && has(&self.endpoints, &path)
        });
        let apis: BTreeSet<_> = apis.map(|(api, _)| *api).collect();
        if apis.is_empty() {
            return None;
        }
        let known_as = self.canonical_id.as_ref().unwrap_or(&self.id);
        let maker = known_as.split_once('/');
        let maker = maker.map(|(maker, _)| words(maker, LONGEST_NAME));
        let name = self.name.unwrap_or_else(|| self.id.clone());
        let (made_by, name) = match name.split_once(": ") {
            Some((made_by, name)) => (Some(words(made_by, LONGEST_NAME)), name),
            None => (None, &*name),
        };
        let description = self.description.unwrap_or_default();
        Some(ListedModel {
            name: words(name, LONGEST_NAME),
            id: self.id,
            description: words(&description, LONGEST_DESCRIPTION),
            maker,
            made_by,
            default_effort,
            efforts,
            always_thinks,
            apis,
            price: self.pricing.and_then(|its| its.read()),
            longest_answer: first_positive([
                self.top_provider
                    .as_ref()
                    .and_then(|its| its.max_completion_tokens),
                self.max_output_tokens,
                self.max_tokens,
                self.limit.as_ref().and_then(|its| its.output),
            ]),
            context: first_positive([
                self.top_provider
                    .as_ref()
                    .and_then(|its| its.context_length),
                self.context_length,
                self.context_window,
                self.limit.as_ref().and_then(|its| its.context),
            ]),
            sees_images: reads.is_some_and(|all| all.iter().any(|its| is_a_picture(its))),
            came_ms,
            trains: self.terms.is_some_and(|its| its.training),
        })
    }
}
