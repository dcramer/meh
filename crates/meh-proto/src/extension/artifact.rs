use super::Named;
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "Said")]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "Said")
)]
pub struct Artifact {
    pub named: Named,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Artifact"))]
struct Said {
    #[serde(default)]
    name: String,
    #[serde(default)]
    icon: String,
}

impl From<Said> for Artifact {
    fn from(Said { name, icon }: Said) -> Self {
        Self {
            named: Named { name, icon },
        }
    }
}
