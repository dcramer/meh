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

pub enum ServerConnection {
    Direct(Box<Client>),
    Runner {
        slot: String,
        hello: Value,
        tools: Mutex<Option<Vec<Value>>>,
    },
    Gateway,
}

impl ServerConnection {
    pub async fn request(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        params: Value,
    ) -> Answer {
        match self {
            Self::Direct(client) => client.request(method, params).await,
            Self::Runner { slot, .. } => {
                outpost
                    .runtime()
                    .local_server_request(slot, method, params)
                    .await
            }
            Self::Gateway => call_gateway(outpost, thread, target, method, params).await,
        }
    }

    pub async fn list_tools(&self, runtime: &dyn Runtime) -> Result<Listed, Refusal> {
        match self {
            Self::Direct(client) => client.list_tools().await,
            Self::Runner { slot, hello, tools } => {
                let listed = runtime.local_server_list_tools(slot).await?;
                *tools.lock().unwrap() = Some(listed.clone());
                let mut listing = skills::Listing::of(hello);
                while let Some(params) = listing.asks() {
                    listing.hears(
                        runtime
                            .local_server_request(slot, skills::LIST, params)
                            .await,
                    );
                }
                Ok(Listed {
                    tools: listed,
                    fresh_for_ms: None,
                    skills: listing.found(),
                })
            }
            Self::Gateway => Err("gateways are learned on the gateway".into()),
        }
    }

    pub fn hello(&self) -> Option<&Value> {
        match self {
            Self::Direct(client) => Some(client.hello()),
            Self::Runner { hello, .. } => Some(hello),
            Self::Gateway => None,
        }
    }

    pub fn known_tools(&self, runtime: &dyn Runtime) -> Option<Vec<Value>> {
        match self {
            Self::Direct(client) => client.known_tools(),
            Self::Runner { slot, tools, .. } => tools
                .lock()
                .unwrap()
                .clone()
                .filter(|_| !runtime.local_server_tools_changed(slot)),
            Self::Gateway => None,
        }
    }

    pub fn tools_changed(&self, runtime: &dyn Runtime) -> bool {
        match self {
            Self::Direct(client) => client.tools_changed(),
            Self::Runner { slot, .. } => runtime.local_server_tools_changed(slot),
            Self::Gateway => false,
        }
    }

    pub fn is_closed(&self, runtime: &dyn Runtime) -> bool {
        match self {
            Self::Direct(client) => client.is_closed(),
            Self::Runner { slot, .. } => runtime.local_server_is_closed(slot),
            Self::Gateway => false,
        }
    }

    pub fn use_token(&self, token: Option<Token>) {
        if let Self::Direct(client) = self {
            client.use_token(token);
        }
    }

    pub async fn end(&self, runtime: &dyn Runtime) {
        match self {
            Self::Direct(client) => client.end().await,
            Self::Runner { slot, .. } => {
                let _ = runtime.stop_local_server(slot).await;
            }
            Self::Gateway => {}
        }
    }

    pub async fn end_direct(&self) {
        if let Self::Direct(client) = self {
            client.end().await;
        }
    }
}

async fn call_gateway(
    outpost: &Outpost,
    thread: ThreadId,
    target: &ServerTarget,
    method: &str,
    params: Value,
) -> Answer {
    let gateway_client = outpost
        .gateway_client()
        .ok_or("this device isn't connected to your gateway")?;
    let connector = target
        .route_key
        .clone()
        .ok_or("meh can't tell which connector that is")?;
    let request = AskConnector { thread, connector };
    gateway_client.call_connector(request, method, params).await
}

pub async fn discover_gateway_server(
    outpost: &Outpost,
    thread: ThreadId,
    target: &ServerTarget,
) -> Result<(Value, Listed), Refusal> {
    let (hello, mut listed) = tokio::try_join!(
        call_gateway(outpost, thread, target, "initialize", json!({})),
        call_gateway(outpost, thread, target, "tools/list", json!({})),
    )?;
    let Value::Array(tools) = listed["tools"].take() else {
        return Err("the gateway didn't say which tools it has".into());
    };
    let mut listing = skills::Listing::of_gateway(&hello);
    while let Some(params) = listing.asks() {
        listing.hears(call_gateway(outpost, thread, target, skills::LIST, params).await);
    }
    let listed = Listed {
        tools,
        fresh_for_ms: None,
        skills: listing.found(),
    };
    Ok((hello, listed))
}
