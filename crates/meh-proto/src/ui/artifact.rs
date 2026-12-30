mod queries;

pub use queries::*;

use crate::{
    id::{LivingArtifactId, ThreadId},
    living_artifact::{
        MAX_ARTIFACT_MESSAGE_BYTES, MAX_DIAGNOSTIC_MESSAGE_BYTES, MAX_DIAGNOSTIC_SOURCE_BYTES,
        StateOp, sanitize_diagnostic_text,
    },
    ui::html_page::{Platform, Theme, sanitize_prompt},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MAX_ARTIFACT_BRIDGE_BYTES: usize = 512 * 1024;
pub const MAX_ARTIFACT_DOWNLOAD_BYTES: usize = 256 * 1024;
pub const MAX_ARTIFACT_PENDING_REQUESTS: usize = 16;
pub const MAX_ARTIFACT_OPS_PER_MUTATION: usize = 64;
pub const MAX_ARTIFACT_COPY_BYTES: usize = 256 * 1024;
pub const MAX_ARTIFACT_EVAL_RESULT_BYTES: usize = 64 * 1024;
pub const MAX_ARTIFACT_TOAST_BYTES: usize = 240;
pub const MAX_ARTIFACT_PATH_BYTES: usize = 1024;
pub const MAX_ARTIFACT_TOPICS: usize = 16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArtifactRequest {
    StateMutate {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        #[cfg_attr(feature = "typescript", ts(type = "unknown[]"))]
        ops: Vec<StateOp>,
    },
    Send {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        text: String,
    },
    Copy {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        text: String,
    },
    Download {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        name: String,
        mime: String,
        data_base64: String,
    },
    Query {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        topic: ArtifactQueryTopic,
        #[serde(default)]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        filter: Value,
    },
    Subscribe {
        topics: Vec<String>,
    },
    OpenThread {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        thread: ThreadId,
    },
    OpenArtifact {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        artifact: LivingArtifactId,
    },
    OpenFile {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        path: String,
        #[serde(default)]
        #[cfg_attr(feature = "typescript", ts(optional))]
        line: Option<u32>,
    },
    Toast {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        message: String,
    },
    Diagnostic {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        source: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        line: Option<u32>,
    },
    EvalResult {
        eval_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        value: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        error: Option<String>,
    },
    KeyDown {
        key: String,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        meta: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        shift: bool,
    },
    KeyUp {
        key: String,
    },
    PointerDown,
}

impl ArtifactRequest {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_ARTIFACT_BRIDGE_BYTES {
            return Err("message exceeds maximum artifact bridge size".to_owned());
        }
        let parsed: Self =
            serde_json::from_str(raw).map_err(|err| format!("invalid artifact request: {err}"))?;
        parsed.validate()?;
        Ok(parsed)
    }

    pub fn id_of(raw: &str) -> Option<u64> {
        serde_json::from_str::<Value>(raw).ok()?.get("id")?.as_u64()
    }

    pub fn id(&self) -> Option<u64> {
        match self {
            Self::StateMutate { id, .. }
            | Self::Send { id, .. }
            | Self::Copy { id, .. }
            | Self::Download { id, .. }
            | Self::Query { id, .. }
            | Self::OpenThread { id, .. }
            | Self::OpenArtifact { id, .. }
            | Self::OpenFile { id, .. }
            | Self::Toast { id, .. } => Some(*id),
            Self::Subscribe { .. }
            | Self::Diagnostic { .. }
            | Self::EvalResult { .. }
            | Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::PointerDown => None,
        }
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::StateMutate { ops, .. } => {
                if ops.is_empty() {
                    return Err("state mutation must include at least one op".to_owned());
                }
                if ops.len() > MAX_ARTIFACT_OPS_PER_MUTATION {
                    return Err(format!(
                        "state mutation exceeds {MAX_ARTIFACT_OPS_PER_MUTATION} ops"
                    ));
                }
                Ok(())
            }
            Self::Send { text, .. } => {
                let cleaned = sanitize_prompt(text);
                if cleaned.trim().is_empty() {
                    return Err("message cannot be empty".to_owned());
                }
                if cleaned.len() > MAX_ARTIFACT_MESSAGE_BYTES {
                    return Err(format!(
                        "message exceeds {MAX_ARTIFACT_MESSAGE_BYTES} bytes"
                    ));
                }
                Ok(())
            }
            Self::Copy { text, .. } => {
                if text.len() > MAX_ARTIFACT_COPY_BYTES {
                    return Err(format!("copy text exceeds {MAX_ARTIFACT_COPY_BYTES} bytes"));
                }
                Ok(())
            }
            Self::Download {
                name, data_base64, ..
            } => {
                if name.trim().is_empty() {
                    return Err("download filename cannot be empty".to_owned());
                }
                let estimated = data_base64.len() / 4 * 3;
                if estimated > MAX_ARTIFACT_DOWNLOAD_BYTES {
                    return Err(format!(
                        "download exceeds {MAX_ARTIFACT_DOWNLOAD_BYTES} bytes"
                    ));
                }
                Ok(())
            }
            Self::Query { topic, filter, .. } => {
                ArtifactQuery::from_parts(*topic, filter.clone()).map(|_| ())
            }
            Self::Subscribe { topics } => {
                if topics.len() > MAX_ARTIFACT_TOPICS {
                    return Err(format!(
                        "cannot subscribe to more than {MAX_ARTIFACT_TOPICS} topics"
                    ));
                }
                if topics.iter().any(|t| t.len() > 64) {
                    return Err("subscription topic name too long".to_owned());
                }
                Ok(())
            }
            Self::OpenThread { .. } | Self::OpenArtifact { .. } => Ok(()),
            Self::OpenFile { path, .. } => {
                let trimmed = path.trim();
                if trimmed.is_empty()
                    || trimmed.len() > MAX_ARTIFACT_PATH_BYTES
                    || trimmed.contains('\0')
                {
                    return Err("invalid file path".to_owned());
                }
                Ok(())
            }
            Self::Toast { message, .. } => {
                let cleaned = sanitize_prompt(message);
                if cleaned.trim().is_empty() {
                    return Err("toast message cannot be empty".to_owned());
                }
                if cleaned.len() > MAX_ARTIFACT_TOAST_BYTES {
                    return Err(format!(
                        "toast message exceeds {MAX_ARTIFACT_TOAST_BYTES} bytes"
                    ));
                }
                Ok(())
            }
            Self::EvalResult { eval_id, .. } => {
                if eval_id.is_empty() || eval_id.len() > 128 {
                    return Err("invalid eval_id".to_owned());
                }
                Ok(())
            }
            Self::Diagnostic { .. }
            | Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::PointerDown => Ok(()),
        }
    }

    pub fn sanitized_diagnostic(&self) -> Option<(String, Option<String>, Option<u32>)> {
        let Self::Diagnostic {
            message,
            source,
            line,
        } = self
        else {
            return None;
        };
        let clean_msg = sanitize_diagnostic_text(message, MAX_DIAGNOSTIC_MESSAGE_BYTES);
        if clean_msg.trim().is_empty() {
            return None;
        }
        let clean_src = source
            .as_deref()
            .map(|s| sanitize_diagnostic_text(s, MAX_DIAGNOSTIC_SOURCE_BYTES))
            .filter(|s| !s.is_empty());
        Some((clean_msg, clean_src, *line))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ArtifactEvent {
    State {
        #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
        state: Value,
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        rev: u64,
        schema_version: u32,
        pending: usize,
        has_conflict: bool,
    },
    ThemeChanged {
        theme: Theme,
        style: BTreeMap<String, String>,
    },
    ContextChanged {
        theme: Theme,
        platform: Platform,
    },
    Resolved {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "unknown"))]
        result: Option<Value>,
    },
    Rejected {
        #[cfg_attr(feature = "typescript", ts(type = "number"))]
        id: u64,
        reason: String,
    },
    Eval {
        eval_id: String,
        script: String,
    },
    TopicChanged {
        topic: ArtifactQueryTopic,
        data: ArtifactTopicData,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_valid_requests_and_rejects_unknown_or_oversized_messages() {
        let ok = ArtifactRequest::parse(
            &json!({
                "type": "state_mutate",
                "id": 7,
                "ops": [{"op": "set", "path": ["filter"], "value": "slow"}]
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(ok.id(), Some(7));

        let unknown = ArtifactRequest::parse(
            &json!({"type": "run_action", "id": 1, "name": "delete"}).to_string(),
        );
        assert!(unknown.is_err());

        let empty_send =
            ArtifactRequest::parse(&json!({"type": "send", "id": 2, "text": "   "}).to_string());
        assert!(empty_send.is_err());

        let diag = ArtifactRequest::parse(
            &json!({
                "type": "diagnostic",
                "message": "Error at meh-app://frame/secret-tok/src/map.js?k=1",
                "source": "meh-app://frame/secret-tok/src/map.js?k=1",
                "line": 12
            })
            .to_string(),
        )
        .unwrap();
        let (msg, src, line) = diag.sanitized_diagnostic().unwrap();
        assert!(!msg.contains("secret-tok"));
        assert_eq!(src.as_deref(), Some("artifact:/src/map.js"));
        assert_eq!(line, Some(12));
    }
}
