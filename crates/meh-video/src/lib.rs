#[cfg(target_vendor = "apple")]
#[path = "apple.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(not(any(windows, target_vendor = "apple")))]
#[path = "nowhere.rs"]
mod system;

#[cfg(any(windows, test))]
mod colors;
#[cfg(any(target_vendor = "apple", test))]
mod parts;

pub use system::{Decoder, IS_HERE};

#[derive(Debug, PartialEq, Eq)]
pub struct Pixels {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CantDecode(pub String);

impl std::fmt::Display for CantDecode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "couldn't decode a video: {}", self.0)
    }
}

impl std::error::Error for CantDecode {}

type Result<T> = std::result::Result<T, CantDecode>;
