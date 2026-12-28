use crate::protocol::SIGN_IN_NEEDED;
use meh_harness::{
    models,
    rpc::{Peer, RpcError},
};
use meh_proto::{event::ModelChoice, profile::Model};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};
use tokio::time::{Instant, timeout_at};

const EFFORT_PROBE_BUDGET: Duration = Duration::from_secs(20);

pub const MODEL_CATEGORY: &str = "model";
pub const MODEL_IDS: &[&str] = &["model"];
pub const EFFORT_CATEGORY: &str = "thought_level";
pub const EFFORT_IDS: &[&str] = &["thought_level", "reasoning_effort"];

#[derive(Clone, Debug, Default)]
pub struct SessionConfig {
    config_options: Value,
    legacy_model: Option<Option<String>>,
}

impl SessionConfig {
    pub fn from_opened(opened: &Value) -> Self {
        let config_options = opened["configOptions"].clone();
        let legacy_model = if option(&config_options, MODEL_CATEGORY, MODEL_IDS).is_none()
            && opened["models"]["availableModels"].as_array().is_some()
        {
            Some(
                opened["models"]["currentModelId"]
                    .as_str()
                    .map(str::to_owned),
            )
        } else {
            None
        };
        Self {
            config_options,
            legacy_model,
        }
    }

    pub fn update_config_options(&mut self, options: Value) {
        self.config_options = options;
        if option(&self.config_options, MODEL_CATEGORY, MODEL_IDS).is_some() {
            self.legacy_model = None;
        }
    }

    pub async fn apply_choice(
        &mut self,
        peer: &Peer,
        session: &str,
        choice: &ModelChoice,
    ) -> Result<(), RpcError> {
        if let Some(current_model) = self.legacy_model.as_mut() {
            if let Some(wanted) = models::chosen(&choice.model).filter(|m| !m.is_empty())
                && current_model.as_deref() != Some(wanted)
            {
                peer.request(
                    "session/set_model",
                    json!({"sessionId": session, "modelId": wanted}),
                )
                .await?;
                *current_model = Some(wanted.to_owned());
            }
            let effort_only = ModelChoice {
                model: String::new(),
                effort: choice.effort.clone(),
            };
            return apply_choice(peer, session, &mut self.config_options, &effort_only).await;
        }
        apply_choice(peer, session, &mut self.config_options, choice).await
    }
}

pub fn option<'a>(options: &'a Value, category: &str, fallback_ids: &[&str]) -> Option<&'a Value> {
    let entries = options.as_array()?;
    entries
        .iter()
        .find(|entry| entry["category"].as_str() == Some(category))
        .or_else(|| {
            fallback_ids.iter().find_map(|id| {
                entries
                    .iter()
                    .find(|entry| entry["id"].as_str() == Some(*id))
            })
        })
}

pub fn values(option: &Value) -> Vec<&Value> {
    let listed = option["options"].as_array().into_iter().flatten();
    listed
        .flat_map(|entry| match entry["options"].as_array() {
            Some(group) => group.iter().collect(),
            None => vec![entry],
        })
        .collect()
}

pub fn current(options: &Value, category: &str, fallback_ids: &[&str]) -> Option<String> {
    let current = option(options, category, fallback_ids)?["currentValue"].as_str()?;
    Some(current.to_owned())
}

pub async fn set(
    peer: &Peer,
    session: &str,
    config_id: &str,
    value: &str,
) -> Result<Value, RpcError> {
    let asked = json!({"sessionId": session, "configId": config_id, "value": value});
    let mut reply = peer.request("session/set_config_option", asked).await?;
    Ok(reply["configOptions"].take())
}

pub async fn apply_choice(
    peer: &Peer,
    session: &str,
    options: &mut Value,
    choice: &ModelChoice,
) -> Result<(), RpcError> {
    let wanted = [
        (
            MODEL_CATEGORY,
            MODEL_IDS,
            models::chosen(&choice.model),
            true,
        ),
        (EFFORT_CATEGORY, EFFORT_IDS, choice.effort.as_deref(), false),
    ];
    for (category, fallback_ids, wanted, always_set_if_changed) in wanted {
        let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty()) else {
            continue;
        };
        let found = option(options, category, fallback_ids);
        let config_id = found
            .and_then(|opt| opt["id"].as_str())
            .unwrap_or(fallback_ids[0])
            .to_owned();
        let is_there = found.is_some_and(|opt| {
            values(opt)
                .iter()
                .any(|value| value["value"].as_str() == Some(wanted))
        });
        let is_set = current(options, category, fallback_ids).as_deref() == Some(wanted);
        if (always_set_if_changed || is_there) && !is_set {
            *options = set(peer, session, &config_id, wanted).await?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RefusedModel {
    Keep,
    Skip,
}

pub async fn list_models(
    peer: &Peer,
    session: &str,
    opened: &Value,
    max_models: usize,
    max_effort_probes: usize,
    refused: RefusedModel,
) -> Result<Vec<Model>, RpcError> {
    let options = &opened["configOptions"];
    let Some(model_option) = option(options, MODEL_CATEGORY, MODEL_IDS) else {
        return Ok(models_from_legacy_field(opened, max_models));
    };
    let config_id = model_option["id"].as_str().unwrap_or(MODEL_IDS[0]);
    let current_id = model_option["currentValue"].as_str();
    let listed = values(model_option);
    let deadline = Instant::now() + EFFORT_PROBE_BUDGET;
    let mut remaining = max_effort_probes;
    let mut models = vec![];
    for mut model in catalog(listed.iter().copied(), "value", current_id, max_models) {
        if model.is_default {
            set_efforts(&mut model, options);
        } else if remaining > 0 && Instant::now() < deadline {
            remaining -= 1;
            match timeout_at(deadline, set(peer, session, config_id, &model.id)).await {
                Ok(Ok(updated)) => set_efforts(&mut model, &updated),
                Ok(Err(RpcError::Refused(code, ..))) if code != SIGN_IN_NEEDED => {
                    if refused == RefusedModel::Skip {
                        continue;
                    }
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => remaining = 0,
            }
        }
        models.push(model);
    }
    Ok(models)
}

fn set_efforts(model: &mut Model, options: &Value) {
    model.efforts = option(options, EFFORT_CATEGORY, EFFORT_IDS)
        .into_iter()
        .flat_map(values)
        .filter_map(|effort| effort["value"].as_str())
        .map(str::to_owned)
        .collect();
    model.default_effort = current(options, EFFORT_CATEGORY, EFFORT_IDS);
}

fn models_from_legacy_field(opened: &Value, max_models: usize) -> Vec<Model> {
    let current_id = opened["models"]["currentModelId"].as_str();
    let listed = opened["models"]["availableModels"]
        .as_array()
        .into_iter()
        .flatten();
    let mut models: Vec<_> = catalog(listed, "modelId", current_id, max_models).collect();
    if let Some(model) = models.first_mut().filter(|model| model.is_default) {
        set_efforts(model, &opened["configOptions"]);
    }
    models
}

fn catalog<'a>(
    listed: impl Iterator<Item = &'a Value> + Clone,
    key: &'a str,
    current_id: Option<&'a str>,
    max_models: usize,
) -> impl Iterator<Item = Model> {
    let default = current_id.and_then(|id| listed.clone().find(|entry| entry[key] == id));
    let mut seen = HashSet::new();
    default
        .into_iter()
        .chain(listed)
        .filter_map(move |entry| {
            let id = entry[key].as_str()?;
            if id.trim().is_empty() || !seen.insert(id) {
                return None;
            }
            Some(Model {
                id: id.to_owned(),
                name: entry["name"].as_str().unwrap_or(id).to_owned(),
                description: entry["description"].as_str().unwrap_or_default().to_owned(),
                efforts: vec![],
                default_effort: None,
                is_default: current_id == Some(id),
                is_older: false,
            })
        })
        .take(max_models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::rpc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, duplex, split};

    #[tokio::test]
    async fn selects_effort_by_category_using_agents_actual_config_id() {
        let (ours, theirs) = duplex(8192);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = rpc::connect(reader, writer, None);
        let (their_r, mut their_w) = split(theirs);
        let mut lines = BufReader::new(their_r).lines();

        let mut options = json!([
            {
                "id": "model",
                "category": "model",
                "currentValue": "acme-1",
                "options": [{"value": "acme-1", "name": "Acme 1"}]
            },
            {
                "id": "reasoning_effort",
                "category": "thought_level",
                "currentValue": "medium",
                "options": [
                    {"value": "low", "name": "low"},
                    {"value": "medium", "name": "medium"},
                    {"value": "high", "name": "high"}
                ]
            }
        ]);
        let choice = ModelChoice {
            model: "acme-1".into(),
            effort: Some("high".into()),
        };

        let client = apply_choice(&peer, "s1", &mut options, &choice);
        let server = async {
            let line = lines.next_line().await.unwrap().unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(msg["method"], "session/set_config_option");
            assert_eq!(msg["params"]["configId"], "reasoning_effort");
            assert_eq!(msg["params"]["value"], "high");
            let reply = json!({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {
                    "configOptions": [
                        {
                            "id": "model",
                            "category": "model",
                            "currentValue": "acme-1",
                            "options": [{"value": "acme-1", "name": "Acme 1"}]
                        },
                        {
                            "id": "reasoning_effort",
                            "category": "thought_level",
                            "currentValue": "high",
                            "options": [
                                {"value": "low", "name": "low"},
                                {"value": "medium", "name": "medium"},
                                {"value": "high", "name": "high"}
                            ]
                        }
                    ]
                }
            });
            their_w
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        };
        let (res, ()) = tokio::join!(client, server);
        res.unwrap();
        assert_eq!(
            current(&options, EFFORT_CATEGORY, EFFORT_IDS).as_deref(),
            Some("high")
        );
    }

    #[tokio::test]
    async fn lists_models_and_efforts_across_category_names() {
        let (ours, theirs) = duplex(8192);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = rpc::connect(reader, writer, None);
        let (their_r, mut their_w) = split(theirs);
        let mut lines = BufReader::new(their_r).lines();

        let opened = json!({
            "sessionId": "s1",
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "currentValue": "a",
                    "options": [
                        {"value": "a", "name": "Model A", "description": "First"},
                        {"value": "b", "name": "Model B", "description": "Second"}
                    ]
                },
                {
                    "id": "reasoning_effort",
                    "category": "thought_level",
                    "currentValue": "medium",
                    "options": [
                        {"value": "low", "name": "low"},
                        {"value": "medium", "name": "medium"}
                    ]
                }
            ]
        });

        let client = list_models(&peer, "s1", &opened, 40, 40, RefusedModel::Keep);
        let server = async {
            let line = lines.next_line().await.unwrap().unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(msg["params"]["configId"], "model");
            assert_eq!(msg["params"]["value"], "b");
            let reply = json!({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {
                    "configOptions": [
                        {
                            "id": "model",
                            "category": "model",
                            "currentValue": "b",
                            "options": [
                                {"value": "a", "name": "Model A"},
                                {"value": "b", "name": "Model B"}
                            ]
                        },
                        {
                            "id": "reasoning_effort",
                            "category": "thought_level",
                            "currentValue": "high",
                            "options": [{"value": "high", "name": "high"}]
                        }
                    ]
                }
            });
            their_w
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        };
        let (models, ()) = tokio::join!(client, server);
        let models = models.unwrap();
        assert_eq!(models.len(), 2);
        assert!(models[0].is_default);
        assert_eq!(models[0].efforts, ["low", "medium"]);
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
        assert!(!models[1].is_default);
        assert_eq!(models[1].efforts, ["high"]);
        assert_eq!(models[1].default_effort.as_deref(), Some("high"));
    }

    #[test]
    fn legacy_catalog_counts_unique_nonempty_models_and_keeps_the_current_one() {
        let listed = [
            json!({"modelId": ""}),
            json!({"modelId": "  "}),
            json!({"modelId": "m0"}),
        ]
        .into_iter()
        .chain((0..451).map(|i| json!({"modelId": format!("m{i}")})))
        .collect::<Vec<_>>();
        let opened = json!({
            "models": {"currentModelId": "m450", "availableModels": listed},
            "configOptions": [{
                "id": "thought_level", "currentValue": "high", "options": [{"value": "high"}]
            }]
        });
        let models = models_from_legacy_field(&opened, 450);
        assert_eq!(models.len(), 450);
        assert!(models[0].is_default);
        assert_eq!(models[0].id, "m450");
        assert_eq!(models[0].efforts, ["high"]);
        assert!(models[1].efforts.is_empty());
        assert_eq!(models[449].id, "m448");
    }

    #[tokio::test]
    async fn selects_legacy_models_via_set_model_and_skips_when_already_current() {
        let (ours, theirs) = duplex(8192);
        let (reader, writer) = split(ours);
        let (peer, _incoming) = rpc::connect(reader, writer, None);
        let (their_r, mut their_w) = split(theirs);
        let mut lines = BufReader::new(their_r).lines();

        let opened = json!({
            "sessionId": "s1",
            "models": {
                "currentModelId": "acme-1",
                "availableModels": [
                    {"modelId": "acme-1", "name": "Acme 1"},
                    {"modelId": "acme-2", "name": "Acme 2"}
                ]
            }
        });
        let mut config = SessionConfig::from_opened(&opened);
        config
            .apply_choice(
                &peer,
                "s1",
                &ModelChoice {
                    model: "acme-1".into(),
                    effort: None,
                },
            )
            .await
            .unwrap();

        let wanted = ModelChoice {
            model: "acme-2".into(),
            effort: Some("high".into()),
        };
        config.update_config_options(json!([
            {
                "id": "reasoning_effort",
                "category": "thought_level",
                "currentValue": "low",
                "options": [
                    {"value": "low", "name": "low"},
                    {"value": "high", "name": "high"}
                ]
            }
        ]));
        let switch = config.apply_choice(&peer, "s1", &wanted);
        let server = async {
            let line = lines.next_line().await.unwrap().unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(msg["method"], "session/set_model");
            assert_eq!(msg["params"]["sessionId"], "s1");
            assert_eq!(msg["params"]["modelId"], "acme-2");
            let reply = json!({"jsonrpc": "2.0", "id": msg["id"], "result": {}});
            their_w
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();

            let line = lines.next_line().await.unwrap().unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(msg["method"], "session/set_config_option");
            assert_eq!(msg["params"]["configId"], "reasoning_effort");
            assert_eq!(msg["params"]["value"], "high");
            let reply = json!({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {
                    "configOptions": [
                        {
                            "id": "reasoning_effort",
                            "category": "thought_level",
                            "currentValue": "high",
                            "options": [
                                {"value": "low", "name": "low"},
                                {"value": "high", "name": "high"}
                            ]
                        }
                    ]
                }
            });
            their_w
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        };
        let (res, ()) = tokio::join!(switch, server);
        res.unwrap();
    }
}
