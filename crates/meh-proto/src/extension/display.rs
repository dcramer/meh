use super::manifest_compat::display;

#[cfg(feature = "schema")]
#[derive(schemars::JsonSchema)]
#[schemars(rename = "Display")]
pub(super) struct Said {
    #[expect(dead_code, reason = "schema-only shape")]
    experimental: Option<bool>,
}

pub fn is_experimental(manifest: &str) -> bool {
    display(manifest)["experimental"] == true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, Package};
    use serde_json::{Value, json};

    #[test]
    fn how_one_is_shown_never_decides_whether_it_works() {
        let its = |display: Value| {
            let ours = json!({"api": API, "panel": {"name": "Toy"}, "display": display});
            json!({"extensions": {"tools.meh": ours}}).to_string()
        };
        for (display, is_marked) in [
            (json!({"experimental": true}), true),
            (json!({"experimental": false}), false),
            (json!({"experimental": "yes"}), false),
            (json!({"experimental": true, "sparkles": 3}), true),
            (json!({}), false),
            (json!([1]), false),
        ] {
            let manifest = its(display);
            assert_eq!(is_experimental(&manifest), is_marked, "{manifest}");
            assert_eq!(Package::new(manifest, "code").can_be_yours(), Ok(()));
        }
        assert!(!is_experimental("{"));
    }
}
