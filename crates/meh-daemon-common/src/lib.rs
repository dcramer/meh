pub mod agent_releases;
pub mod blob_extraction;
pub mod blocking_mutex;
pub mod config;
pub mod credential_proxy;
pub mod database_copy;
pub mod disk_reserve;
pub mod files;
pub mod formatting;
pub mod git_command;
pub mod git_credentials;
pub mod git_request;
pub mod group_access;
pub mod home;
pub mod host_environment;
pub mod http_response;
pub mod http_stream;
pub mod icon_drawing;
pub mod incoming_file;
pub mod internet;
pub mod keyed_lock;
pub mod machine_id;
pub mod mcp;
pub mod mcp_servers;
pub mod media;
pub mod migrate;
pub mod native_agents;
pub mod operation_lock;
pub mod packs;
pub mod ports;
pub mod private;
pub mod random_token;
pub mod secrets;
pub mod service_request;
pub mod space_instructions;
pub mod stored_secrets;
pub mod target_columns;
pub mod temp_dir;
pub mod thread_validation;
pub mod update;

pub use meh_harness::{notes, now_ms, process, processes, rpc, timed_command};
pub use meh_link::cli_error;

use std::fmt::{Debug, Display};

pub fn log_error<T>(what: &str, result: Result<T, impl Display + Debug>) -> Option<T> {
    result
        .map_err(|error| meh_telemetry::report!(error, "{what}"))
        .ok()
}
