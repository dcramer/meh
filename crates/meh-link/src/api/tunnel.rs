use super::endpoint::{Duplex, endpoint};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};

pub const WORKER_PATH: &str = "/link/tunnels/{to}";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectToPort {
    pub thread: ThreadId,
    pub port: u16,
}

endpoint!(
    ConnectToPort: POST "/v2/threads/{thread}/ports/{port}/connect" (thread, port), Admin => Duplex {
        const SENDS_A_FILE: bool = true;
    }
);

pub fn worker_path(to: &str) -> String {
    WORKER_PATH.replace("{to}", to)
}
