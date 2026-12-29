use axum::{
    body::Body,
    http::{HeaderMap, Method},
};
use meh_link::api::command_proxy::CommandProxyRequest;

pub struct ServiceRequest {
    pub target: CommandProxyRequest,
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Body,
}
