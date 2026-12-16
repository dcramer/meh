//! One content model for messages, tool results and attachments (TC1).
//!
//! The kinds are MCP's, used even for agents that don't speak MCP.

use crate::id::BlobId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bytes either travel with the event or stay on the worker until shown (TC5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Data {
    Text(String),
    Base64(String),
    Blob {
        id: BlobId,
        bytes: u64,
        /// It was [`Data::Text`].
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        text: bool,
    },
}

/// Anything bigger than this is stored as a blob rather than sent in the stream. Every
/// app that opens the thread would get all of it, each time.
pub const INLINE_LIMIT: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Image {
        mime: String,
        data: Data,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Audio {
        mime: String,
        data: Data,
    },
    ResourceLink {
        uri: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
    Resource {
        uri: String,
        mime: String,
        data: Data,
    },
    Structured {
        value: Value,
    },
    /// An MCP App. `server` is shown as "App from <server>" (V10).
    App {
        server: String,
        uri: String,
        html: Data,
        /// Network domains the server declared. Empty means no network (IA5).
        #[serde(default)]
        domains: Vec<String>,
        input: Value,
        result: Value,
    },
}

impl Block {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// Read one item of an MCP result. `None` for kinds we don't know, which
    /// callers skip rather than fail on.
    pub fn from_mcp(item: &Value) -> Option<Self> {
        let str = |value: &Value, key: &str| value.get(key)?.as_str().map(str::to_owned);
        let mime = |value: &Value| str(value, "mimeType");
        Some(match item.get("type")?.as_str()? {
            "text" => Self::Text {
                text: str(item, "text")?,
            },
            "image" => Self::Image {
                mime: mime(item)?,
                data: Data::Base64(str(item, "data")?),
                name: None,
            },
            "audio" => Self::Audio {
                mime: mime(item)?,
                data: Data::Base64(str(item, "data")?),
            },
            "resource_link" => Self::ResourceLink {
                uri: str(item, "uri")?,
                name: str(item, "name")?,
                mime: mime(item),
            },
            "resource" => {
                let resource = item.get("resource")?;
                let data = str(resource, "text")
                    .map(Data::Text)
                    .or_else(|| str(resource, "blob").map(Data::Base64))?;
                let mime = mime(resource).unwrap_or_else(|| "text/plain".to_owned());
                Self::Resource {
                    uri: str(resource, "uri")?,
                    mime,
                    data,
                }
            }
            _ => return None,
        })
    }

    /// Worth showing on its own instead of folding away with its step (TC2).
    pub fn stands_alone(&self) -> bool {
        !matches!(self, Self::Text { .. } | Self::Structured { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_mcp_results_and_skips_what_it_does_not_know() {
        let items = [
            json!({"type": "text", "text": "hi"}),
            json!({"type": "image", "data": "aGk=", "mimeType": "image/png"}),
            json!({"type": "resource", "resource": {"uri": "file:///a", "text": "x"}}),
            json!({"type": "hologram"}),
            json!({"type": "image", "data": "no type"}),
        ];
        let blocks: Vec<_> = items.iter().filter_map(Block::from_mcp).collect();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], Block::text("hi"));
        assert_eq!(
            blocks.iter().map(Block::stands_alone).collect::<Vec<_>>(),
            [false, true, true]
        );
    }
}
