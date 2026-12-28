pub mod annotation;
pub mod cursor;
#[cfg(unix)]
pub mod host;
pub mod mode;
pub mod view;
pub mod viewer;
pub mod viewport;

pub fn mime_of(picture: &[u8]) -> Option<&'static str> {
    match picture {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        _ => None,
    }
}

fn is_answered(input: &meh_link::api::Input) -> bool {
    use meh_link::api::Input;
    matches!(input, Input::Copy { .. } | Input::Point { over: false, .. })
}
