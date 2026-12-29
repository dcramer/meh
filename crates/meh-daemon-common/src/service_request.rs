use axum::{
    body::Body,
    http::{HeaderMap, Method},
};
use meh_link::api::door::AskThroughDoor;

pub struct ServiceRequest {
    pub target: AskThroughDoor,
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Body,
}
