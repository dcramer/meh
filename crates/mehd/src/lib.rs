pub mod adapter;
pub mod agent_versions;
pub mod arriving;
pub mod aside;
pub mod cli;
pub mod clones;
pub mod config;
pub mod connectors;
pub mod daemon;
pub mod desk;
pub mod doctor;
pub mod door;
pub mod elsewhere;
pub mod follow;
pub mod found_servers;
pub mod gateway;
pub mod github;
pub mod google;
pub mod install;
pub mod janitor;
pub mod link;
pub mod machine;
pub mod migrate;
pub mod moving;
pub mod moving_out;
pub mod names;
pub mod npm;
pub mod own_agents;
pub mod panels;
pub mod panics;
pub mod pc;
pub mod problem;
pub mod processes;
pub mod proxy;
pub mod prs;
pub mod reporting;
pub mod rpc;
pub mod secrets;
pub mod service;
pub mod stepping_in;
pub mod store;
pub mod tags;
pub mod terminal;
pub mod tools;
pub mod traced;
pub mod trial;
pub mod update;
pub mod waits;
pub mod words;
pub mod worker;
pub mod worktree;

fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
