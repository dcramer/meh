pub mod adapter;
mod announcing;
mod arriving;
mod aside;
pub mod cli;
pub mod commands;
pub mod config;
mod connectors;
pub mod daemon;
pub mod desk;
mod doctor;
pub mod door;
mod files;
pub mod gateway;
pub mod git;
pub mod habitat;
pub mod harness;
pub mod home;
pub mod install;
pub mod internet;
mod lifted;
pub mod link;
mod load;
pub mod log;
mod machine;
mod mcp;
mod migrate;
pub mod moving;
mod names;
mod notes;
mod one_at_a_time;
pub mod open_files;
mod packs;
mod panels;
mod panics;
mod passage;
mod patience;
mod pc;
pub mod ports;
mod post;
mod way;
pub use meh_link::problem;
#[cfg(test)]
mod no_agents;
mod private;
mod process;
mod processes;
mod programs;
mod proxy;
mod repository;
mod rpc;
pub mod runner;
mod scratch;
pub mod search_path;
mod secrets;
pub mod service;
mod spare;
mod steps;
pub mod store;
mod streamed;
mod swapping;
mod terminal;
pub mod tools;
mod traced;
pub mod update;
mod words;
pub mod worker;
#[cfg(test)]
mod world;

use meh_proto::id::ThreadId;
use std::fmt::{Debug, Display};

fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn new_thread() -> ThreadId {
    ThreadId::made_at(now_ms())
}

fn log_error<T>(what: &str, result: Result<T, impl Display + Debug>) -> Option<T> {
    result
        .map_err(|error| meh_telemetry::report!(error, "{what}"))
        .ok()
}
