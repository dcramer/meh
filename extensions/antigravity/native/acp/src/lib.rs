mod self_started_turns;
mod session;

use meh_harness::Native;
pub use session::{start, start_through};

pub const AGENT: Native = Native {
    live: || Box::new(session::Live),
    ..meh_antigravity::AGENT
};
