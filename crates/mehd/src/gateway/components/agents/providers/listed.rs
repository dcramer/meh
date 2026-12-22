use meh_link::api::provider_keys::ListedModel;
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
}

#[derive(Deserialize)]
struct Architecture {
    #[serde(default)]
    output_modalities: Option<Vec<String>>,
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

impl Said {
    fn for_an_agent(self, provider: &Provider) -> Option<ListedModel> {
        let has = |all: &Option<Vec<String>>, what: &str| {
            all.as_ref()
                .is_none_or(|all| all.iter().any(|its| its == what))
        };
        let writes = self.architecture.and_then(|its| its.output_modalities);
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
            Some((made_by, name)) => (Some(made_by.to_owned()), name.to_owned()),
            None => (None, name),
        };
        let reasoning = self.reasoning.unwrap_or_default();
        let efforts = reasoning.supported_efforts.unwrap_or_default();
        Some(ListedModel {
            id: self.id,
            name,
            description: self.description.unwrap_or_default(),
            maker,
            made_by,
            default_effort: reasoning.default_effort.filter(|its| efforts.contains(its)),
            efforts,
            apis,
        })
    }
}
