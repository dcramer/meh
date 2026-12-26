use super::ServerTarget;
use crate::{
    mcp::{Answer, Client, Listed, Refusal, Token, skills},
    outpost::Outpost,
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
        outpost: &Outpost,
        thread: ThreadId,
        at: &ServerTarget,
        method: &str,
        params: Value,
    ) -> Answer {
        match self {
            Self::Ours(client) => client.request(method, params).await,
            Self::Runner { slot, .. } => {
                outpost
                    .runtime()
                    .local_server_request(slot, method, params)
                    .await
            }
            Self::Gateways => ask(outpost, thread, at, method, params).await,
        }
    }

    pub async fn list_tools(&self, runtime: &dyn Runtime) -> Result<Listed, Refusal> {
        match self {
            Self::Ours(client) => client.list_tools().await,
            Self::Runner { slot, hello, tools } => {
                let listed = runtime.local_server_list_tools(slot).await?;
                *tools.lock().unwrap() = Some(listed.clone());
                let mut its = skills::Listing::of(hello);
                while let Some(params) = its.asks() {
                    its.hears(
                        runtime
                            .local_server_request(slot, skills::LIST, params)
                            .await,
                    );
                }
                Ok(Listed {
                    tools: listed,
                    fresh_for_ms: None,
                    skills: its.found(),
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

async fn ask(
    outpost: &Outpost,
    thread: ThreadId,
    at: &ServerTarget,
    method: &str,
    params: Value,
) -> Answer {
    let gateway_client = outpost
        .gateway_client()
        .ok_or("this device isn't connected to your gateway")?;
    let connector = at
        .route_key
        .clone()
        .ok_or("meh can't tell which connector that is")?;
    let asked = AskConnector { thread, connector };
    gateway_client.call_connector(asked, method, params).await
}

pub async fn learn(
    outpost: &Outpost,
    thread: ThreadId,
    at: &At,
) -> Result<(Value, Listed), Refusal> {
    let (hello, mut listed) = tokio::try_join!(
        ask(outpost, thread, at, "initialize", json!({})),
        ask(outpost, thread, at, "tools/list", json!({})),
    )?;
    let Value::Array(tools) = listed["tools"].take() else {
        return Err("the gateway didn't say which tools it has".into());
    };
    let mut its = skills::Listing::of_gateway(&hello);
    while let Some(params) = its.asks() {
        its.hears(ask(outpost, thread, at, skills::LIST, params).await);
    }
    let listed = Listed {
        tools,
        fresh_for_ms: None,
        skills: its.found(),
    };
    Ok((hello, listed))
}
