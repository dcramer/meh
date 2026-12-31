mod adapter;
mod session;

pub use adapter::{Adapter, SessionStart};
use meh_harness::Native;
pub use session::start;

pub const AGENT: Native = Native {
    live: || Box::new(session::Live::default()),
    ..meh_claude::AGENT
};
