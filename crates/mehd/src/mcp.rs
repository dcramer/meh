use crate::rpc;
use serde_json::{Value, json};
use std::sync::Mutex;

mod http;
mod stdio;

pub use http::{Address, same_place_only};
pub use stdio::Start;

const PROTOCOL: &str = "2025-06-18";
const APPS: &str = "io.modelcontextprotocol/ui";
pub const PAGE: &str = "text/html;profile=mcp-app";

const LARGEST_ANSWER: usize = 32 * 1024 * 1024;
const TOO_LARGE: &str = "it sent more than 32 MB at once, which meh doesn't take";

pub type Answer = Result<Value, Refusal>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cause {
    NotLetIn,
    NoProgram,
    #[default]
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: i64,
    pub message: String,
    pub cause: Cause,
}

impl Refusal {
    fn because(cause: Cause, message: String) -> Self {
        Self {
            cause,
            ..message.into()
        }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self {
            code: rpc::INTERNAL,
            message,
            cause: Cause::default(),
        }
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.message
    }
}

pub enum Place {
    Program(Start),
    Web(Address),
}

enum Link {
    Program(stdio::Program),
    Web(http::Web),
}

pub struct Client {
    link: Link,
    hello: Value,
    tools: Mutex<Option<Vec<Value>>>,
}

impl Client {
    pub async fn connect(place: Place) -> Result<Self, Refusal> {
        let link = match place {
            Place::Program(start) => Link::Program(stdio::Program::start(&start)?),
            Place::Web(address) => Link::Web(http::Web::new(address)?),
        };
        Ok(Self {
            hello: link.greet().await?,
            link,
            tools: Mutex::default(),
        })
    }

    pub fn hello(&self) -> &Value {
        &self.hello
    }

    pub async fn request(&self, method: &str, params: Value) -> Answer {
        self.link.request(method, params).await
    }

    pub fn known_tools(&self) -> Option<Vec<Value>> {
        let changed = match &self.link {
            Link::Program(program) => program.saw_tools_change(),
            Link::Web(_) => false,
        };
        self.tools.lock().unwrap().clone().filter(|_| !changed)
    }

    pub fn tools_changed(&self) -> bool {
        match &self.link {
            Link::Program(program) => program.tools_changed(),
            Link::Web(_) => false,
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<Value>, Refusal> {
        let (mut tools, mut size, mut cursor) = (vec![], 0, Value::Null);
        for _ in 0..100 {
            let params = if cursor.is_null() {
                json!({})
            } else {
                json!({"cursor": cursor})
            };
            let mut reply = self.request("tools/list", params).await?;
            if let Value::Array(more) = reply["tools"].take() {
                size += more
                    .iter()
                    .map(|tool| tool.to_string().len())
                    .sum::<usize>();
                tools.extend(more);
            }
            if size > LARGEST_ANSWER {
                return Err(TOO_LARGE.into());
            }
            cursor = reply["nextCursor"].take();
            if !cursor.is_string() {
                break;
            }
        }
        *self.tools.lock().unwrap() = Some(tools.clone());
        Ok(tools)
    }

    pub fn is_closed(&self) -> bool {
        match &self.link {
            Link::Program(program) => program.is_closed(),
            Link::Web(web) => web.is_lost(),
        }
    }

    pub fn forgot_us(&self) -> bool {
        matches!(&self.link, Link::Web(web) if web.is_lost())
    }

    pub fn use_token(&self, token: Option<String>) {
        if let Link::Web(web) = &self.link {
            web.use_token(token);
        }
    }
}

impl Link {
    async fn greet(&self) -> Answer {
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {"extensions": {APPS: {"mimeTypes": [PAGE]}}},
            "clientInfo": {"name": "meh", "version": meh_link::release::VERSION},
        });
        let hello = self.request("initialize", hello).await?;
        match self {
            Self::Program(program) => program.notify("notifications/initialized")?,
            Self::Web(web) => {
                web.speak(hello["protocolVersion"].as_str());
                web.notify("notifications/initialized").await?;
            }
        }
        Ok(hello)
    }

    async fn request(&self, method: &str, params: Value) -> Answer {
        match self {
            Self::Program(program) => program.request(method, params).await,
            Self::Web(web) => web.request(method, params).await,
        }
    }
}
