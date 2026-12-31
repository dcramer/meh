use agent_client_protocol_schema::v2::{
    BackgroundWork, ClientRequest, ExtRequest, Meta, OtherBackgroundWork, OtherSessionUpdate,
    RequestId, SessionUpdate,
};
use meh_proto::event::{Blocked, workflow::Workflow};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, value::to_raw_value};
use std::sync::Arc;

pub trait MetaExtension: Serialize + DeserializeOwned {
    const KEY: &str;

    fn to_meta(&self) -> Meta {
        let value = serde_json::to_value(self).unwrap_or_default();
        Meta::from_iter([(Self::KEY.to_owned(), value)])
    }

    fn from_meta(meta: Option<&Meta>) -> Option<Self> {
        Self::deserialize(meta?.get(Self::KEY)?).ok()
    }
}

pub trait UpdateExtension: Serialize + DeserializeOwned {
    const NAME: &str;

    fn to_update(&self) -> SessionUpdate {
        let fields = match serde_json::to_value(self) {
            Ok(Value::Object(fields)) => fields,
            _ => Meta::new(),
        };
        let update = OtherSessionUpdate::new(Self::NAME, fields.into_iter().collect());
        SessionUpdate::Other(update)
    }

    fn from_update(update: &OtherSessionUpdate) -> Option<Self> {
        let is_it = update.session_update == Self::NAME;
        let fields = is_it.then(|| update.fields.clone().into_iter().collect())?;
        serde_json::from_value(Value::Object(fields)).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeUpTime {
    pub at_ms: Option<u64>,
}

impl MetaExtension for WakeUpTime {
    const KEY: &str = "tools.meh/wakeUpTime";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelCost {
    pub usd: f64,
}

impl MetaExtension for ModelCost {
    const KEY: &str = "tools.meh/modelCost";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowProgress(pub Workflow);

impl MetaExtension for WorkflowProgress {
    const KEY: &str = "tools.meh/workflow";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentQuestion {
    pub waits: bool,
}

impl MetaExtension for AgentQuestion {
    const KEY: &str = "tools.meh/agentQuestion";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinsTurn {}

impl MetaExtension for JoinsTurn {
    const KEY: &str = "tools.meh/joinsTurn";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InferredReceipt {
    pub can_be_checked: bool,
}

impl MetaExtension for InferredReceipt {
    const KEY: &str = "tools.meh/inferredReceipt";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpTool {
    pub server: String,
    pub tool: String,
}

impl MetaExtension for McpTool {
    const KEY: &str = "tools.meh/mcpTool";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftRunning {}

impl MetaExtension for LeftRunning {
    const KEY: &str = "tools.meh/leftRunning";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseTiming {
    pub began_ms: u64,
    pub ended_ms: u64,
    pub first_chunk_ms: Option<u64>,
    pub model: Option<String>,
    pub cut_off: bool,
}

impl UpdateExtension for ResponseTiming {
    const NAME: &str = "_tools.meh/response_timing";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseBlocked(pub Blocked);

impl UpdateExtension for ResponseBlocked {
    const NAME: &str = "_tools.meh/response_blocked";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionReplaced {
    pub session: String,
}

impl UpdateExtension for SessionReplaced {
    const NAME: &str = "_tools.meh/session_replaced";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerSettled {
    pub request: RequestId,
    pub was_taken: bool,
}

impl UpdateExtension for AnswerSettled {
    const NAME: &str = "_tools.meh/answer_settled";
}

pub const UNSETTLED_SCHEDULE: &str = "_tools.meh/unsettled_schedule";
pub const WATCHER: &str = "_tools.meh/watcher";

pub fn background(kind: &str) -> BackgroundWork {
    BackgroundWork::Other(OtherBackgroundWork::new(kind, Default::default()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveToBackground {
    pub session_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedToBackground {
    pub has_moved: bool,
}

impl MoveToBackground {
    pub const METHOD: &str = "_tools.meh/move_to_background";

    pub fn to_request(&self) -> serde_json::Result<ClientRequest> {
        let params = Arc::from(to_raw_value(self)?);
        let request = ExtRequest::new(Self::METHOD, params);
        Ok(ClientRequest::ExtMethodRequest(Box::new(request)))
    }
}
