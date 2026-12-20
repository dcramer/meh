use super::At;
use crate::{
    desk::Desk,
    mcp::{Answer, Client, Refusal},
};
use meh_link::api::mcp::AskConnector;
use meh_proto::id::ThreadId;
use serde_json::{Value, json};

pub enum Reach {
    Ours(Box<Client>),
    Gateways,
}

impl Reach {
    pub async fn request(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        method: &str,
        params: Value,
    ) -> Answer {
        match self {
            Self::Ours(client) => client.request(method, params).await,
            Self::Gateways => ask(desk, thread, at, method, params).await,
        }
    }

    pub fn known_tools(&self) -> Option<Vec<Value>> {
        match self {
            Self::Ours(client) => client.known_tools(),
            Self::Gateways => None,
        }
    }

    pub fn tools_changed(&self) -> bool {
        matches!(self, Self::Ours(client) if client.tools_changed())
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

async fn ask(desk: &Desk, thread: ThreadId, at: &At, method: &str, params: Value) -> Answer {
    let way = desk
        .way()
        .ok_or("this device isn't connected to your gateway")?;
    let connector = at
        .leads
        .clone()
        .ok_or("meh can't tell which connector that is")?;
    let asked = AskConnector { thread, connector };
    way.connector(asked, method, params).await
}

pub async fn learn(desk: &Desk, thread: ThreadId, at: &At) -> Result<(Value, Vec<Value>), Refusal> {
    let (hello, mut listed) = tokio::try_join!(
        ask(desk, thread, at, "initialize", json!({})),
        ask(desk, thread, at, "tools/list", json!({})),
    )?;
    match listed["tools"].take() {
        Value::Array(tools) => Ok((hello, tools)),
        _ => Err("the gateway didn't say which tools it has".into()),
    }
}
