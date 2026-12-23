use serde_json::Value;

const DISPLAY: &str = "tools.meh.display";

pub fn display(manifest: &str) -> Value {
    let it: Value = serde_json::from_str(manifest).unwrap_or_default();
    it["extensions"][DISPLAY].clone()
}

pub fn is_experimental(manifest: &str) -> bool {
    display(manifest)["experimental"] == true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::Package;
    use serde_json::json;

    #[test]
    fn how_one_is_shown_never_decides_whether_it_works() {
        let its = |display: Value| {
            let ours = json!({"api": 1, "panel": {"name": "Toy"}});
            json!({"extensions": {"tools.meh": ours, DISPLAY: display}}).to_string()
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
