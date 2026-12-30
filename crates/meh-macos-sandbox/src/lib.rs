#![cfg(target_os = "macos")]

pub const PORT_INTERPOSE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/port_interpose"));
pub const SANDBOX_PROBE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sandbox_probe"));
