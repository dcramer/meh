mod sources;

use flate2::read::GzDecoder;
use std::{io::Read as _, sync::LazyLock};

pub use sources::in_source;

pub const CONVERSATION: &str = include_str!(concat!(env!("OUT_DIR"), "/conversation.html"));
pub const MODEL_VIEWER: &str = include_str!(concat!(env!("OUT_DIR"), "/model.html"));
pub const MERMAID_SCRIPT_HASH: &str = include_str!(concat!(env!("OUT_DIR"), "/mermaid.hash"));
pub const FRAME: &str = include_str!(concat!(env!("OUT_DIR"), "/frame.html"));
pub const VIEW_HEAD: &str = include_str!("../view.html");
pub const BEFORE_A_SHOWN_PAGE: &str = include_str!("../shown.html");

const MERMAID_VIEWER_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mermaid.html.gz"));

static MERMAID_VIEWER_BYTES: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut out = Vec::new();
    GzDecoder::new(MERMAID_VIEWER_GZ)
        .read_to_end(&mut out)
        .expect("bundled mermaid.html.gz is valid gzip");
    out
});

#[must_use]
pub fn mermaid_viewer() -> &'static [u8] {
    &MERMAID_VIEWER_BYTES
}

#[must_use]
pub fn mermaid_policy() -> String {
    [
        "default-src 'none'".to_owned(),
        format!("script-src {}", MERMAID_SCRIPT_HASH.trim()),
        "style-src 'unsafe-inline'".to_owned(),
        "img-src data: blob:".to_owned(),
        "media-src 'none'".to_owned(),
        "font-src data:".to_owned(),
        "connect-src 'none'".to_owned(),
        "frame-src 'none'".to_owned(),
        "form-action 'none'".to_owned(),
        "base-uri 'none'".to_owned(),
        "sandbox allow-scripts".to_owned(),
    ]
    .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_before_a_shown_page_starts_the_page() {
        assert!(BEFORE_A_SHOWN_PAGE.starts_with("<!doctype html><style>"));
    }

    #[test]
    fn mermaid_viewer_inflates_a_standalone_document_with_a_hashed_policy() {
        let html = std::str::from_utf8(mermaid_viewer()).unwrap();
        assert!(html.starts_with("<!doctype html><title>Mermaid</title><style>"));
        assert!(MERMAID_VIEWER_GZ.len() < html.len() / 2);
        let policy = mermaid_policy();
        assert!(policy.contains("script-src 'sha256-"));
        assert!(policy.contains("media-src 'none'"));
        assert!(policy.contains("connect-src 'none'"));
        assert!(policy.ends_with("sandbox allow-scripts"));
        assert!(!policy.contains("allow-forms"));
    }
}
