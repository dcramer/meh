pub mod measured;
mod requests;
#[cfg(test)]
mod tests;

pub use requests::{get_load, routes};
