#![cfg(target_os = "macos")]

pub const PORTS_FROM_THE_BLOCK: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/ports_from_the_block"));
pub const TRIES_TO_GET_OUT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tries_to_get_out"));
