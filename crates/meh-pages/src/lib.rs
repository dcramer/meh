mod sources;

pub use sources::in_source;

pub const CONVERSATION: &str = include_str!(concat!(env!("OUT_DIR"), "/conversation.html"));
pub const BEFORE_A_MODEL: &str = include_str!(concat!(env!("OUT_DIR"), "/model.html"));
pub const BEFORE_A_SHOWN_PAGE: &str = include_str!("../shown.html");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_before_a_shown_page_starts_the_page() {
        assert!(BEFORE_A_SHOWN_PAGE.starts_with("<!doctype html><style>"));
    }

    #[test]
    fn a_model_goes_where_its_page_looks_for_it() {
        assert!(BEFORE_A_MODEL.ends_with(r#"<script id="model" type="text/plain">"#));
    }
}
