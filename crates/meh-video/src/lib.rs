#[cfg(target_vendor = "apple")]
#[path = "apple.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;

#[cfg(any(target_vendor = "apple", test))]
mod h264_nal;
#[cfg(any(windows, target_os = "linux", test))]
mod nv12;

pub use system::{Decoder, is_here};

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
