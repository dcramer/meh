use crate::build::hex;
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

pub fn sum_of(picture: &[u8]) -> String {
    hex(Sha256::new().chain_update(picture))
}
