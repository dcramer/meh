use crate::{build::hex, shared::setting::CantSet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "typescript",
    derive(ts_rs::TS),
    ts(rename = "ProjectIconImage")
)]
pub struct Icon {
    pub sum: String,
    #[serde(default)]
    pub fades_on_dark: bool,
    #[serde(default)]
    pub fades_on_light: bool,
}

pub const GLYPHS: &[&str] = &[
    "house",
    "building-2",
    "landmark",
    "briefcase",
    "graduation-cap",
    "book",
    "terminal",
    "code-xml",
    "database",
    "server",
    "cpu",
    "network",
    "bot",
    "brain",
    "bug",
    "wrench",
    "hammer",
    "flask-conical",
    "globe",
    "cloud",
    "smartphone",
    "monitor",
    "gamepad-2",
    "package",
    "rocket",
    "plane",
    "car",
    "truck",
    "sailboat",
    "anchor",
    "sun",
    "moon",
    "star",
    "flame",
    "zap",
    "sprout",
    "tree-pine",
    "mountain",
    "cat",
    "bird",
    "fish",
    "heart",
    "music",
    "palette",
    "camera",
    "pen",
    "feather",
    "scissors",
    "compass",
    "map",
    "telescope",
    "lamp",
    "lightbulb",
    "hourglass",
    "shield",
    "key-round",
    "flag",
    "trophy",
    "crown",
    "gem",
    "mail",
    "calendar",
    "message-circle",
    "shopping-cart",
    "coffee",
    "utensils",
    "layers",
    "target",
    "chart-column",
    "sparkles",
    "umbrella",
    "stethoscope",
];
pub const TINTS: u8 = 6;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Icon>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glyph: Option<String>,
}

impl IconOverride {
    pub fn from_image(image: Icon) -> Self {
        Self {
            image: Some(image),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn keeping_glyph_of(mut self, before: Option<&Self>) -> Self {
        if self.glyph.is_none() {
            let same_letters = before.filter(|before| before.label == self.label);
            self.glyph = same_letters.and_then(|before| before.glyph.clone());
        }
        self
    }

    pub fn normalized(&self) -> Result<Option<Self>, CantSet> {
        if self.image.is_some() {
            return Err(CantSet::because("upload project icons directly"));
        }
        if let Some(glyph) = &self.glyph
            && !GLYPHS.contains(&glyph.as_str())
        {
            return Err(CantSet::because("that icon isn't one of meh's"));
        }
        if self.tint.is_some_and(|tint| tint >= TINTS) {
            return Err(CantSet::because("icon colour must be between 0 and 5"));
        }
        let label = self.label.as_deref().map(str::trim);
        let label = label.filter(|label| !label.is_empty());
        let label = label.map(normalized_label).transpose()?;
        let icon = Self {
            label,
            ..self.clone()
        };
        Ok((!icon.is_empty()).then_some(icon))
    }
}

fn normalized_label(letters: &str) -> Result<String, CantSet> {
    if !letters.chars().all(char::is_alphabetic) {
        return Err(CantSet::because("icon letters can only contain letters"));
    }
    let upper: String = letters.chars().flat_map(char::to_uppercase).collect();
    if upper.chars().count() > 2 {
        return Err(CantSet::because("icon letters can be at most 2 characters"));
    }
    Ok(upper)
}

pub fn sum_of(picture: &[u8]) -> String {
    hex(Sha256::new().chain_update(picture))
}
