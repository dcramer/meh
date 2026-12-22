use meh_proto::ui::View;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastDrawn {
    pub view: View,
    #[serde(default)]
    pub up: Value,
}
