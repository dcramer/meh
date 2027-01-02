mod automations;
mod delivery;
mod polling;
mod subscribing;

pub use automations::{check_event, schedule_automations};
pub use delivery::{device_is_back, threads_changed};
#[cfg(any(test, feature = "test"))]
pub use polling::poll_now;
pub use subscribing::{list, list_in, subscribe};

#[cfg(test)]
pub(super) use {automations::follow_automations, polling::poll};

pub fn follow(view: &mut crate::View) {
    polling::follow(view);
    schedule_automations(view);
}

#[cfg(test)]
mod tests;
