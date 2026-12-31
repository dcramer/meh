use meh_harness::rpc::{Peer, RpcError};
use meh_proto::content::{Block, Data};
use serde_json::{Value, json};

pub const PROTOCOL_VERSION: u64 = 1;
pub const SIGN_IN_NEEDED: i64 = -32000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientCapabilities {
    pub elicitation_form: bool,
    pub meta: Option<Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PromptCapabilities {
    pub image: bool,
    pub audio: bool,
    pub embedded_context: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentCapabilities {
    pub auth_methods: Vec<AuthMethod>,
    pub resume_session: bool,
    pub load_session: bool,
    pub close_session: bool,
    pub additional_directories: bool,
    pub prompt: PromptCapabilities,
    pub steering_supported: bool,
    pub raw: Value,
}

impl AgentCapabilities {
    pub fn from_initialize(raw: Value) -> Self {
        let auth_methods = raw["authMethods"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|method| {
                Some(AuthMethod {
                    id: method["id"].as_str()?.to_owned(),
                    name: method["name"].as_str()?.to_owned(),
                    description: method["description"].as_str().map(str::to_owned),
                })
            })
            .collect();
        let caps = &raw["agentCapabilities"];
        let resume = &caps["sessionCapabilities"]["resume"];
        let resume_session = resume.is_object() || resume == true;
        let load_session = caps["loadSession"].as_bool().unwrap_or(false);
        let close = &caps["sessionCapabilities"]["close"];
        let close_session = close.is_object() || close == true;
        let additional = &caps["sessionCapabilities"]["additionalDirectories"];
        let additional_directories = additional.is_object() || additional == true;
        let prompt_caps = &caps["promptCapabilities"];
        let prompt = PromptCapabilities {
            image: prompt_caps["image"].as_bool().unwrap_or(false),
            audio: prompt_caps["audio"].as_bool().unwrap_or(false),
            embedded_context: prompt_caps["embeddedContext"].as_bool().unwrap_or(false),
        };
        let steering_supported = raw["_meta"]["steering"]["supported"]
            .as_bool()
            .unwrap_or(false);
        Self {
            auth_methods,
            resume_session,
            load_session,
            close_session,
            additional_directories,
            prompt,
            steering_supported,
            raw,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this agent doesn't accept {0} attachments")]
pub struct UnsupportedBlock(pub &'static str);

pub async fn initialize(
    peer: &Peer,
    client_version: &str,
    capabilities: &ClientCapabilities,
    auth_method: Option<&str>,
) -> Result<AgentCapabilities, RpcError> {
    let client = json!({"name": "meh", "title": "meh", "version": client_version});
    let mut client_caps = serde_json::Map::new();
    client_caps.insert(
        "fs".to_owned(),
        json!({"readTextFile": false, "writeTextFile": false}),
    );
    client_caps.insert("terminal".to_owned(), Value::Bool(false));
    client_caps.insert("session".to_owned(), json!({"compaction": {}}));
    if capabilities.elicitation_form {
        client_caps.insert("elicitation".to_owned(), json!({"form": {}}));
    }
    if let Some(meta) = &capabilities.meta {
        client_caps.insert("_meta".to_owned(), meta.clone());
    }
    let hello = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientInfo": client,
        "clientCapabilities": Value::Object(client_caps),
    });
    let about = peer.request("initialize", hello).await?;
    if let Some(method_id) = auth_method {
        peer.request("authenticate", json!({"methodId": method_id}))
            .await?;
    }
    Ok(AgentCapabilities::from_initialize(about))
}

pub fn session_id(opened: &Value) -> Option<String> {
    opened["sessionId"].as_str().map(str::to_owned)
}

pub fn encode_prompt(
    content: &[Block],
    capabilities: Option<&PromptCapabilities>,
) -> Result<Vec<Value>, UnsupportedBlock> {
    let mut blocks = content.iter().peekable();
    let mut prompt = vec![];
    while let Some(block) = blocks.next() {
        let part = match block {
            Block::Text { text } => {
                let mut joined = text.clone();
                while let Some(Block::Text { text }) = blocks.peek() {
                    joined.push_str("\n\n");
                    joined.push_str(text);
                    blocks.next();
                }
                json!({"type": "text", "text": joined})
            }
            Block::Image {
                mime,
                data: Data::Base64(data),
                ..
            } => {
                if capabilities.is_some_and(|caps| !caps.image) {
                    return Err(UnsupportedBlock("image"));
                }
                json!({"type": "image", "mimeType": mime, "data": data})
            }
            Block::Audio {
                mime,
                data: Data::Base64(data),
                ..
            } => {
                if capabilities.is_some_and(|caps| !caps.audio) {
                    return Err(UnsupportedBlock("audio"));
                }
                json!({"type": "audio", "mimeType": mime, "data": data})
            }
            Block::ResourceLink { uri, name, .. } => {
                json!({"type": "resource_link", "uri": uri, "name": name})
            }
            Block::Resource {
                uri,
                mime,
                data: Data::Text(text),
                ..
            } => {
                if capabilities.is_some_and(|caps| !caps.embedded_context) {
                    return Err(UnsupportedBlock("embedded resource"));
                }
                let resource = json!({"uri": uri, "mimeType": mime, "text": text});
                json!({"type": "resource", "resource": resource})
            }
            Block::Resource {
                uri,
                mime,
                data: Data::Base64(blob),
                ..
            } => {
                if capabilities.is_some_and(|caps| !caps.embedded_context) {
                    return Err(UnsupportedBlock("embedded resource"));
                }
                let resource = json!({"uri": uri, "mimeType": mime, "blob": blob});
                json!({"type": "resource", "resource": resource})
            }
            _ => continue,
        };
        prompt.push(part);
    }
    Ok(prompt)
}

pub fn is_activity(update: &Value) -> bool {
    let kind = update["sessionUpdate"].as_str();
    let does = [
        "agent_message_chunk",
        "agent_thought_chunk",
        "tool_call",
        "plan",
    ];
    kind.is_some_and(|kind| does.contains(&kind))
}

pub fn refuse_request(peer: &Peer, id: Value, method: &str) {
    let _ = if method == "session/request_permission" {
        peer.respond(id, json!({"outcome": {"outcome": "cancelled"}}))
    } else {
        peer.refuse(id, method)
    };
}

pub fn respond_permission(peer: &Peer, id: Value, method: &str, params: &Value, allow: bool) {
    if !allow || method != "session/request_permission" {
        refuse_request(peer, id, method);
        return;
    }
    let options = params["options"].as_array().into_iter().flatten();
    let mut once = options.filter(|choice| choice["kind"] == "allow_once");
    if let Some(option_id) = once.find_map(|choice| choice["optionId"].as_str()) {
        let yes = json!({"outcome": "selected", "optionId": option_id});
        let _ = peer.respond(id, json!({"outcome": yes}));
    } else {
        refuse_request(peer, id, method);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agent_capabilities_from_initialize() {
        let caps = AgentCapabilities::from_initialize(json!({
            "protocolVersion": 1,
            "authMethods": [
                {"id": "login", "name": "Login", "description": "In the browser"},
                {"id": "token", "name": "Token"}
            ],
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": {
                    "image": true,
                    "audio": false,
                    "embeddedContext": true
                },
                "sessionCapabilities": {
                    "resume": {},
                    "additionalDirectories": {}
                }
            },
            "_meta": {
                "steering": { "supported": true }
            }
        }));
        assert_eq!(
            caps.auth_methods,
            [
                AuthMethod {
                    id: "login".into(),
                    name: "Login".into(),
                    description: Some("In the browser".into())
                },
                AuthMethod {
                    id: "token".into(),
                    name: "Token".into(),
                    description: None
                },
            ]
        );
        assert!(caps.resume_session);
        assert!(caps.load_session);
        assert!(caps.additional_directories);
        assert!(caps.prompt.image);
        assert!(!caps.prompt.audio);
        assert!(caps.prompt.embedded_context);
        assert!(caps.steering_supported);
    }

    #[test]
    fn omitted_capabilities_only_allow_text_and_links() {
        let caps = AgentCapabilities::from_initialize(json!({"agentCapabilities": {}}));
        assert!(caps.auth_methods.is_empty());
        assert!(!caps.resume_session);
        assert!(!caps.prompt.image);
        assert!(!caps.prompt.audio);
        assert!(!caps.prompt.embedded_context);
        assert_eq!(caps.prompt, PromptCapabilities::default());
    }

    #[test]
    fn rejects_unsupported_prompt_modalities_when_capabilities_are_checked() {
        let audio =
            Block::from_mcp(&json!({"type": "audio", "mimeType": "audio/wav", "data": "YQ=="}))
                .unwrap();
        let caps = PromptCapabilities {
            image: true,
            audio: false,
            embedded_context: true,
        };
        assert_eq!(
            encode_prompt(std::slice::from_ref(&audio), Some(&caps)),
            Err(UnsupportedBlock("audio"))
        );
        assert!(encode_prompt(&[audio], None).is_ok());
    }
}
