mod delivery;
mod polling;
mod subscribing;

pub use delivery::{device_is_back, threads_changed};
pub use polling::follow;
#[cfg(any(test, feature = "test"))]
pub use polling::poll_now;
pub use subscribing::{list, subscribe};

#[cfg(test)]
mod tests;
