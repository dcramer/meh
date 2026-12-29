use crate::shared::ToolOwner;
use meh_proto::id::{DeviceId, ProfileId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case")]
pub enum SignInTo {
    Profile {
        profile: ProfileId,
        #[serde(default)]
        on: Option<DeviceId>,
    },
    Connector {
        connector: ToolOwner,
    },
}
