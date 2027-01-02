mod automatic;
mod automations;
mod delivery;
mod polling;
mod subscribing;

pub use automations::{check_event, schedule_subscriptions};
pub use delivery::{device_is_back, threads_changed};
#[cfg(any(test, feature = "test"))]
pub use polling::poll_now;
pub use subscribing::{list, list_in, subscribe};

pub(super) use automatic::follow_threads;
#[cfg(test)]
pub(super) use {automations::follow_automations, polling::poll};

pub fn follow(view: &mut crate::View) {
    polling::follow(view);
    schedule_subscriptions(view);
}

#[cfg(test)]
mod tests;
