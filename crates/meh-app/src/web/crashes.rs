#[cfg_attr(target_os = "linux", path = "crashes/linux.rs")]
#[cfg_attr(target_os = "macos", path = "crashes/mac.rs")]
#[cfg_attr(windows, path = "crashes/windows.rs")]
mod native;

pub use native::build;
