use meh_proto::pr::display::{PrDisplay, Tone};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProjectIcon {
    Tile {
        label: String,
        tint: u8,
        glyph: Option<String>,
        image: Option<ProjectImage>,
    },
    Chat,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProjectImage {
    pub sum: String,
    pub fades_on_dark: bool,
    pub fades_on_light: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct PullRequests {
    pub icon: String,
    pub tone: Tone,
    pub words: String,
    pub says: String,
    pub each: Vec<PrDisplay>,
}
