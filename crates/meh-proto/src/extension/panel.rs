use super::Named;
use serde::{Deserialize, de::IgnoredAny};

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
    draws: IgnoredAny,
}

impl From<Said> for Panel {
    fn from(said: Said) -> Self {
        let Said {
            name,
            icon,
            opens,
            draws: IgnoredAny,
        } = said;
        let named = Named { name, icon };
        Self { named, opens }
    }
}

impl Panel {
    pub(super) fn is_all_known(&self) -> Result<(), String> {
        match self.opens.as_ref().filter(|its| !OPENS.contains(&&***its)) {
            Some(odd) => Err(format!("panel: opens is file or change, and not {odd}")),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::extension::{API, MIN_API, Package, ours_in};
    use serde_json::{Value, json};

    #[test]
    fn what_a_panel_said_it_cant_do_without_is_read_and_does_nothing() {
        let draws = |api: u32, kinds: Value| {
            let panel = json!({"name": "Toy", "icon": "box", "draws": kinds});
            let manifest = json!({"extensions": {"tools.meh": {"api": api, "panel": panel}}});
            Package::new(manifest.to_string(), "")
        };
        for api in MIN_API..=API {
            let graph = draws(api, json!(["graph", "a kind from nowhere"]));
            assert_eq!(graph.is_all_known(), Ok(()));
            let panel = ours_in(&graph.manifest).unwrap().panel.unwrap();
            assert_eq!(panel.named.name, "Toy");
        }
    }

    #[test]
    fn a_panel_opens_files_or_changes_and_nothing_else() {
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
