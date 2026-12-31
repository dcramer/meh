mod agent;
mod client;
pub mod content;

pub use agent::{AcpAgent, Connection, DEFAULT, EFFORT, MODEL, ToAgent, serve};
use agent_client_protocol_schema::v2::{AgentNotification, AgentResponse, Error};
pub use client::Client;
use tokio::sync::oneshot;

#[derive(Clone, Debug)]
pub enum Message {
    Response {
        id: i64,
        result: Box<Result<AgentResponse, Error>>,
    },
    Notification(Box<AgentNotification>),
}

#[derive(Debug)]
pub enum FromAgent {
    Message(Message),
    Flushed(oneshot::Sender<()>),
    Closed(Option<String>),
}
