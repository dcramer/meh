use super::ServerTarget;
use crate::{local_device::LocalDevice, runner::Runtime};
use meh_daemon_common::mcp::{Answer, Client, Elicitation, Listed, Refusal, Token, skills};
use meh_link::api::{
    gateway_rpc::Elicit,
    mcp::{AskConnector, ConnectorReply},
};
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::sync::Mutex;

#[derive(Clone)]
pub(super) struct Request {
    pub params: Value,
    pub elicitation: Option<meh_proto::id::QuestionId>,
    pub call_id: Option<String>,
}

impl From<Value> for Request {
    fn from(params: Value) -> Self {
        Self {
            params,
            elicitation: None,
            call_id: None,
        }
    }
}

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
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        request: impl Into<Request>,
    ) -> Answer {
        match self
            .request_reply(local_device, thread, target, method, request)
            .await?
        {
            ConnectorReply::Mcp(value) => Ok(value),
            ConnectorReply::Permission(perm) => Ok(json!({
                "content": [{ "type": "text", "text": perm.for_the_agent }]
            })),
        }
    }

    pub async fn request_reply(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        method: &str,
        request: impl Into<Request>,
    ) -> Result<ConnectorReply, Refusal> {
        let Request {
            params,
            elicitation,
            call_id,
        } = request.into();
        let worker = local_device.worker();
        match self {
            Self::Direct(client) => {
                let handler = elicitation
                    .map(|call| {
                        let worker = worker.clone();
                        Elicitation::new(move |params| {
                            let worker = worker.clone();
                            async move {
                                worker
                                    .elicit(Elicit {
                                        sequence: None,
                                        thread,
                                        call,
                                        params,
                                    })
                                    .await
                            }
                        })
                    })
                    .unwrap_or_default();
                client
                    .request_with(method, params, handler)
                    .await
                    .map(ConnectorReply::Mcp)
            }
            Self::Runner { slot, .. } => local_device
                .runtime()
                .local_server_request_with(slot, method, params, elicitation)
                .await
                .map(ConnectorReply::Mcp),
            Self::Gateway => {
                call_gateway(
                    local_device,
                    thread,
                    target,
                    method,
                    params,
                    elicitation,
                    call_id,
                )
                .await
            }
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
                    events: None,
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
    local_device: &LocalDevice,
    thread: ThreadId,
    target: &ServerTarget,
    method: &str,
    params: Value,
    elicitation: Option<meh_proto::id::QuestionId>,
    call_id: Option<String>,
) -> Result<ConnectorReply, Refusal> {
    let gateway_client = local_device
        .gateway_client()
        .ok_or("this device isn't connected to your gateway")?;
    let connector = target
        .route_key
        .clone()
        .ok_or("meh can't tell which connector that is")?;
    let request = AskConnector {
        thread,
        connector,
        elicitation,
        call_id,
    };
    gateway_client.call_connector(request, method, params).await
}

async fn call_gateway_mcp(
    local_device: &LocalDevice,
    thread: ThreadId,
    target: &ServerTarget,
    method: &str,
    params: Value,
    elicitation: Option<meh_proto::id::QuestionId>,
) -> Answer {
    match call_gateway(
        local_device,
        thread,
        target,
        method,
        params,
        elicitation,
        None,
    )
    .await?
    {
        ConnectorReply::Mcp(value) => Ok(value),
        ConnectorReply::Permission(_) => {
            Err("unexpected permission response outside tools/call".into())
        }
    }
}

pub async fn discover_gateway_server(
    local_device: &LocalDevice,
    thread: ThreadId,
    target: &ServerTarget,
) -> Result<(Value, Listed), Refusal> {
    let (hello, mut listed) = tokio::try_join!(
        call_gateway_mcp(local_device, thread, target, "initialize", json!({}), None),
        call_gateway_mcp(local_device, thread, target, "tools/list", json!({}), None),
    )?;
    let Value::Array(tools) = listed["tools"].take() else {
        return Err("the gateway didn't say which tools it has".into());
    };
    let mut listing = skills::Listing::of_gateway(&hello);
    while let Some(params) = listing.asks() {
        listing.hears(
            call_gateway_mcp(local_device, thread, target, skills::LIST, params, None).await,
        );
    }
    let listed = Listed {
        tools,
        fresh_for_ms: None,
        skills: listing.found(),
        events: None,
    };
    Ok((hello, listed))
}
