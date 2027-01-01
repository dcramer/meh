mod polling;
mod subscribing;

pub use polling::follow;
pub use subscribing::{list, subscribe};

#[cfg(test)]
mod tests;
