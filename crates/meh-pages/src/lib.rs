mod sources;

pub use sources::in_source;

pub const CONVERSATION: &str = include_str!(concat!(env!("OUT_DIR"), "/conversation.html"));
pub const MODEL_VIEWER: &str = include_str!(concat!(env!("OUT_DIR"), "/model.html"));
pub const FRAME: &str = include_str!(concat!(env!("OUT_DIR"), "/frame.html"));
pub const BEFORE_A_VIEW: &str = include_str!("../view.html");
pub const BEFORE_A_SHOWN_PAGE: &str = include_str!("../shown.html");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_before_a_shown_page_starts_the_page() {
        assert!(BEFORE_A_SHOWN_PAGE.starts_with("<!doctype html><style>"));
    }
}
