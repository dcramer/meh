use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub name: String,
    pub icon: String,
    pub draws: Vec<String>,
}

#[cfg(test)]
mod tests {
    use crate::extension::{Package, ours_in};
    use serde_json::{Value, json};

    #[test]
    fn a_panel_says_what_it_cant_do_without_to_any_api_and_never_a_typo() {
        let draws = |kinds: Value| {
            let panel = json!({"name": "Toy", "icon": "box", "draws": kinds});
            let manifest = json!({"extensions": {"tools.meh": {"api": 1, "panel": panel}}});
            Package::new(manifest.to_string(), "")
        };
        let graph = draws(json!(["graph", "pull_request"]));
        assert_eq!(graph.is_all_known(), Ok(()));
        let panel = ours_in(&graph.manifest).unwrap().panel.unwrap();
        assert_eq!(panel.draws, ["graph", "pull_request"]);
        for typo in ["grahp", "Graph", "unknown", ""] {
            let why = draws(json!([typo])).is_all_known().unwrap_err();
            assert!(why.contains("draws has"), "{typo}: {why}");
        }
    }
}
