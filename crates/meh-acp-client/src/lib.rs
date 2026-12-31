mod agent;
mod client;
pub mod content;
pub mod form;

pub use agent::{AcpAgent, Connection, DEFAULT, EFFORT, MODEL, ToAgent};
use agent_client_protocol_schema::v2::{
    AgentNotification, AgentRequest, AgentResponse, CancelRequestNotification, Error, RequestId,
};
pub use client::Client;
use meh_harness::Capabilities;
use tokio::sync::oneshot;

#[derive(Clone, Debug)]
pub enum Message {
    Response {
        id: i64,
        result: Box<Result<AgentResponse, Error>>,
    },
    Notification(Box<AgentNotification>),
    Request {
        id: RequestId,
        request: Box<AgentRequest>,
    },
    Cancel(CancelRequestNotification),
}

#[derive(Debug)]
pub enum FromAgent {
    Message(Message),
    Flushed(oneshot::Sender<()>),
    Capabilities(Capabilities),
    Closed(Option<String>),
}
