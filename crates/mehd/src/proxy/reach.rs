use super::At;
use crate::{
    desk::Desk,
    mcp::{Answer, Client, Listed, Refusal, Token},
    runner::Runtime,
};
use meh_link::api::mcp::AskConnector;
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::sync::Mutex;

pub enum Reach {
    Ours(Box<Client>),
    Runner {
        slot: String,
        hello: Value,
        tools: Mutex<Option<Vec<Value>>>,
    },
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
            Self::Runner { slot, .. } => {
                desk.runtime()
                    .local_server_request(slot, method, params)
                    .await
            }
            Self::Gateways => ask(desk, thread, at, method, params).await,
        }
    }

    pub async fn list_tools(&self, runtime: &dyn Runtime) -> Result<Listed, Refusal> {
        match self {
            Self::Ours(client) => client.list_tools().await,
            Self::Runner { slot, tools, .. } => {
                let listed = runtime.local_server_list_tools(slot).await?;
                *tools.lock().unwrap() = Some(listed.clone());
                Ok(Listed {
                    tools: listed,
                    fresh_for_ms: None,
                })
            }
            Self::Gateways => Err("gateways are learned on the gateway".into()),
        }
    }

    pub fn hello(&self) -> Option<&Value> {
        match self {
            Self::Ours(client) => Some(client.hello()),
            Self::Runner { hello, .. } => Some(hello),
            Self::Gateways => None,
        }
    }

    pub fn known_tools(&self, runtime: &dyn Runtime) -> Option<Vec<Value>> {
        match self {
            Self::Ours(client) => client.known_tools(),
            Self::Runner { slot, tools, .. } => tools
                .lock()
                .unwrap()
                .clone()
                .filter(|_| !runtime.local_server_tools_changed(slot)),
            Self::Gateways => None,
        }
    }

    pub fn tools_changed(&self, runtime: &dyn Runtime) -> bool {
        match self {
            Self::Ours(client) => client.tools_changed(),
            Self::Runner { slot, .. } => runtime.local_server_tools_changed(slot),
            Self::Gateways => false,
        }
    }

    pub fn is_closed(&self, runtime: &dyn Runtime) -> bool {
        match self {
            Self::Ours(client) => client.is_closed(),
            Self::Runner { slot, .. } => runtime.local_server_is_closed(slot),
            Self::Gateways => false,
        }
    }

    pub fn use_token(&self, token: Option<Token>) {
        if let Self::Ours(client) = self {
            client.use_token(token);
        }
    }

    pub async fn end(&self, runtime: &dyn Runtime) {
        match self {
            Self::Ours(client) => client.end().await,
            Self::Runner { slot, .. } => {
                let _ = runtime.stop_local_server(slot).await;
            }
            Self::Gateways => {}
        }
    }

    pub async fn end_direct(&self) {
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
