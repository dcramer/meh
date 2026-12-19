use super::At;
use crate::{
    mcp::{Answer, Client, Refusal},
    passage::Way,
};
use meh_link::api::mcp::AskConnector;
use meh_proto::id::ThreadId;
use serde_json::{Value, json};

pub enum Reach {
    Ours(Box<Client>),
    Gateways(Way),
}

impl Reach {
    pub async fn request(&self, thread: ThreadId, at: &At, method: &str, params: Value) -> Answer {
        match self {
            Self::Ours(client) => client.request(method, params).await,
            Self::Gateways(way) => ask(way, thread, at, method, params).await,
        }
    }

    pub fn known_tools(&self) -> Option<Vec<Value>> {
        match self {
            Self::Ours(client) => client.known_tools(),
            Self::Gateways(_) => None,
        }
    }

    pub fn tools_changed(&self) -> bool {
        matches!(self, Self::Ours(client) if client.tools_changed())
    }

    pub fn should_greet_again(&self) -> bool {
        matches!(self, Self::Ours(client) if client.should_greet_again())
    }

    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Ours(client) if client.is_closed())
    }

    pub fn use_token(&self, token: Option<String>) {
        if let Self::Ours(client) = self {
            client.use_token(token);
        }
    }

    pub async fn end(&self) {
        if let Self::Ours(client) = self {
            client.end().await;
        }
    }
}

async fn ask(way: &Way, thread: ThreadId, at: &At, method: &str, params: Value) -> Answer {
    let connector = at
        .leads
        .clone()
        .ok_or("meh can't tell which connector that is")?;
    let asked = AskConnector { thread, connector };
    way.connector(asked, method, params).await
}

pub async fn learn(way: &Way, thread: ThreadId, at: &At) -> Result<(Value, Vec<Value>), Refusal> {
    let (hello, mut listed) = tokio::try_join!(
        ask(way, thread, at, "initialize", json!({})),
        ask(way, thread, at, "tools/list", json!({})),
    )?;
    match listed["tools"].take() {
        Value::Array(tools) => Ok((hello, tools)),
        _ => Err("the gateway didn't say which tools it has".into()),
    }
}
