pub mod adapter;
pub mod agent_socket;
pub(crate) mod artifact_store;
pub mod cli;
pub mod commands;
mod connector_cache;
pub mod daemon;
mod doctor;
mod gateway_client;
pub mod gateway_server;
pub mod gateway_transfer;
pub mod git;
mod git_proxy;
pub mod habitat;
pub mod harness;
pub mod install;
pub mod link;
pub mod local_device;
pub mod log;
mod mcp_proxy;
mod mdns_advertiser;
mod names;
pub mod open_files;
mod panels;
mod panics;
pub use meh_link::cli_error;
#[cfg(test)]
mod consistent_status_tests;
#[cfg(test)]
mod event_end_to_end_tests;
#[cfg(test)]
mod permission_end_to_end_tests;
mod program_lookup;
mod proxied;
mod remote_git;
mod repository;
pub mod runner;
pub mod search_path;
pub mod service;
#[cfg(test)]
mod simulation;
mod space_folder;
mod steps;
pub mod store;
mod subthread_notifications;
mod system_load;
mod terminal;
#[cfg(test)]
mod test_worker;
pub mod tools;
mod traced;
pub mod worker;

use meh_daemon_common::log_error;
use meh_harness::{notes, now_ms, process, processes, rpc, timed_command};
use meh_proto::id::ThreadId;

fn new_thread() -> ThreadId {
    ThreadId::made_at(now_ms())
}
