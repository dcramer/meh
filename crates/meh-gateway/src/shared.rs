pub mod access;
pub mod account;
pub mod api;
pub mod commands;
pub mod cut_off;
pub mod devices;
pub mod error;
pub mod finished;
pub mod flags;
pub mod github;
pub mod partial_file;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "a request from an agent uses the rest")
)]
pub mod permissions;
pub mod repositories;
pub mod servers;
pub mod settings;
pub mod sign_ins;
pub mod signing_in;
pub mod skills_found;
pub mod streams;
pub mod threads;
