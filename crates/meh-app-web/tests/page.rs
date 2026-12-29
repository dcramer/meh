#[cfg(not(windows))]
#[path = "page/real.rs"]
mod real;

fn main() {
    #[cfg(not(windows))]
    real::runs();
}
