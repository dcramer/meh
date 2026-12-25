use super::Named;
use crate::ui::View;
use serde::Deserialize;

const OPENS: [&str; 2] = ["file", "change"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "Said")]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "Said")
)]
pub struct Panel {
    pub named: Named,
    pub opens: Option<String>,
    pub draws: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Panel"))]
struct Said {
    #[serde(default)]
    name: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    opens: Option<String>,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(default)]
    draws: Vec<String>,
}

impl From<Said> for Panel {
    fn from(said: Said) -> Self {
        let Said {
            name,
            icon,
            opens,
            draws,
        } = said;
        let named = Named { name, icon };
        Self {
            named,
            opens,
            draws,
        }
    }
}

impl Panel {
    pub(super) fn is_all_known(&self) -> Result<(), String> {
        if let Some(odd) = self.opens.as_ref().filter(|its| !OPENS.contains(&&***its)) {
            return Err(format!("panel: opens is file or change, and not {odd}"));
        }
        match self.draws.iter().find(|kind| !View::has_a_kind(kind)) {
            Some(odd) => Err(format!(
                "panel: draws has {odd}, which isn't something a panel can return. \
                 Name it as ui does, such as graph or table"
            )),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::extension::{API, Package, ours_in};
    use serde_json::{Value, json};

    #[test]
    fn a_panel_says_what_it_cant_do_without_to_any_api_and_never_a_typo() {
        let draws = |api: u32, kinds: Value| {
            let panel = json!({"name": "Toy", "icon": "box", "draws": kinds});
            let manifest = json!({"extensions": {"tools.meh": {"api": api, "panel": panel}}});
            Package::new(manifest.to_string(), "")
        };
        for api in 1..=API {
            let graph = draws(api, json!(["graph", "pull_request"]));
            assert_eq!(graph.is_all_known(), Ok(()));
            let panel = ours_in(&graph.manifest).unwrap().panel.unwrap();
            assert_eq!(panel.draws, ["graph", "pull_request"]);
        }
        for typo in ["grahp", "Graph", "unknown", ""] {
            let why = draws(API, json!([typo])).is_all_known().unwrap_err();
            assert!(why.contains("draws has"), "{typo}: {why}");
        }
        for (opens, is_known) in [
            ("file", true),
            ("change", true),
            ("files", false),
            ("", false),
        ] {
            let panel = json!({"name": "Toy", "icon": "box", "opens": opens});
            let manifest = json!({"extensions": {"tools.meh": {"api": API, "panel": panel}}});
            let its = Package::new(manifest.to_string(), "");
            assert_eq!(its.is_all_known().is_ok(), is_known, "{opens}");
        }
    }
}
