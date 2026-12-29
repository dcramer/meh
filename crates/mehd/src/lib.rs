pub mod adapter;
pub mod agent_releases;
pub mod agent_socket;
mod blob_extraction;
mod blocking_mutex;
pub mod cli;
pub mod commands;
pub mod config;
mod connector_cache;
mod credential_proxy;
pub mod daemon;
mod database_copy;
mod disk_reserve;
mod doctor;
mod files;
mod formatting;
pub mod gateway;
mod gateway_client;
pub mod gateway_server;
pub mod gateway_transfer;
pub mod git;
mod git_command;
mod git_credentials;
mod git_proxy;
mod git_request;
mod group_access;
pub mod habitat;
pub mod harness;
pub mod home;
mod host_environment;
mod http_response;
mod http_stream;
mod icon_drawing;
mod incoming_file;
pub mod install;
pub mod internet;
mod keyed_lock;
pub mod link;
pub mod local_device;
pub mod log;
mod machine_id;
mod mcp;
mod mcp_proxy;
mod mcp_servers;
mod mdns_advertiser;
mod media;
mod migrate;
mod names;
mod native_agents;
pub mod open_files;
mod operation_lock;
mod packs;
mod panels;
mod panics;
pub mod ports;
pub use meh_link::problem;
#[cfg(test)]
mod consistent_status_tests;
#[cfg(test)]
mod permission_end_to_end_tests;
mod private;
mod program_lookup;
mod proxied;
mod random_token;
mod remote_git;
mod repository;
pub mod runner;
pub mod search_path;
mod secrets;
pub mod service;
mod service_request;
#[cfg(test)]
mod simulation;
mod steps;
pub mod store;
mod stored_secrets;
mod subthread_notifications;
mod system_load;
mod temp_dir;
mod terminal;
#[cfg(test)]
mod test_worker;
mod thread_validation;
pub mod tools;
mod traced;
pub mod update;
pub mod worker;

use meh_harness::{notes, now_ms, process, processes, rpc, timed_command};
use meh_proto::id::ThreadId;
use std::fmt::{Debug, Display};

fn new_thread() -> ThreadId {
    ThreadId::made_at(now_ms())
}

fn log_error<T>(what: &str, result: Result<T, impl Display + Debug>) -> Option<T> {
    result
        .map_err(|error| meh_telemetry::report!(error, "{what}"))
        .ok()
}
