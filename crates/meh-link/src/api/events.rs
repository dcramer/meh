pub use meh_proto::event::{EventOutcome, ReceivedEvent, TakenOutcome};

use crate::shared::ToolOwner;
use meh_proto::id::EventSubscriptionId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AvailableEvent {
    pub whose: ToolOwner,
    pub connector: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input_schema: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JoinedSubscription {
    pub subscription: EventSubscriptionId,
    pub connector: String,
    pub event: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventReceipt {
    pub is_over: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<TakenOutcome>,
}
