use super::endpoint::endpoint;
use crate::shared::{
    State,
    setting::{CantSet, Setting},
};
use meh_proto::id::ProfileId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProfile {
    pub profile: ProfileId,
}

endpoint!(RemoveProfile: DELETE "/v2/profiles/{profile}" (profile), Admin => ());

impl Setting for RemoveProfile {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        state.remove_profile(self.profile);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("removed profile {}", state.profile_name(self.profile))
    }
}
