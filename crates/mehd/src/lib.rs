pub mod adapter;
mod aside;
pub mod cli;
pub mod config;
mod connectors;
pub mod daemon;
pub mod desk;
mod doctor;
pub mod door;
pub mod gateway;
pub mod github;
pub mod home;
pub mod install;
pub mod link;
mod load;
mod machine;
mod migrate;
pub mod moving;
mod names;
mod panels;
mod panics;
mod pc;
pub mod ports;
pub mod problem;
mod processes;
mod proxy;
mod reporting;
mod rpc;
mod secrets;
pub mod service;
mod spare;
pub mod store;
mod terminal;
pub mod tools;
mod traced;
pub mod update;
mod words;
pub mod worker;
mod worktree;

use meh_proto::id::ThreadId;

fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn new_thread() -> ThreadId {
    ThreadId::made_at(now_ms())
}

fn log_error<T>(what: &str, result: Result<T, impl std::fmt::Display>) -> Option<T> {
    result
        .map_err(|error| tracing::error!("exception.message" = %error, "{what}"))
        .ok()
}
