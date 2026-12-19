use super::endpoint::{File, Means, endpoint};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetIcon {
    pub sum: String,
}

endpoint!(GetIcon: GET "/v2/icons/{sum}" (sum), Read => File);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookForIcons {}

endpoint!(LookForIcons: POST "/v2/icons/look" (), Admin => () {
    const MEANS: Means = Means::Begun;
});
