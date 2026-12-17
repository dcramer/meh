pub mod adapter;
mod agent_versions;
mod arriving;
mod aside;
pub mod cli;
mod clones;
pub mod config;
mod connectors;
pub mod daemon;
pub mod desk;
mod doctor;
pub mod door;
mod elsewhere;
mod follow;
mod found_servers;
pub mod gateway;
pub mod github;
mod google;
pub mod home;
pub mod install;
mod janitor;
pub mod link;
mod machine;
mod migrate;
pub mod moving;
pub mod moving_out;
mod names;
mod npm;
mod own_agents;
mod panels;
mod panics;
mod pc;
pub mod ports;
pub mod problem;
mod processes;
mod proxy;
mod prs;
mod reporting;
mod rpc;
mod secrets;
pub mod service;
mod spare;
mod stepping_in;
pub mod store;
mod tags;
mod terminal;
pub mod tools;
mod traced;
pub mod trial;
pub mod update;
mod waits;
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
