//! Types shared by mehd, the `meh` CLI and the apps.
//!
//! Nothing here does I/O. IDs in comments (GW10, TC1, ...) refer to the design
//! notes linked from `docs/v1.md`.

pub mod content;
pub mod event;
pub mod hlc;
pub mod id;
pub mod pr;
pub mod profile;
pub mod quota;
pub mod thread;
pub mod ui;
