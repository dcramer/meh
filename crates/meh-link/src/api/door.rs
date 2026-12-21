use crate::shared::State;
use meh_proto::{
    extension::{Commands, ExtensionId, ours_in},
    id::{DeviceId, ThreadId},
};
use serde::{Deserialize, Serialize};

pub const PATH: &str = "/link/door";
pub const FROM_THE_SERVICE: &str = "meh-from-the-service";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskThroughDoor {
    pub thread: ThreadId,
    pub extension: ExtensionId,
    pub command: String,
    pub mark: String,
    pub opened_for: String,
    pub url: String,
}

impl AskThroughDoor {
    pub fn path(&self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("all of it is only text");
        format!("{PATH}?{asked}")
    }

    pub fn is_for_one_of(&self, commands: &Commands) -> bool {
        let its = commands.get(&self.command);
        its.is_some_and(|its| its.mark() == self.mark)
    }
}

pub fn opened_for(
    state: &State,
    device: DeviceId,
    id: ExtensionId,
    command: &str,
) -> Result<String, String> {
    let kept = state.extensions.get(id.as_str());
    let kept = kept.ok_or_else(|| format!("{command} was removed from meh"))?;
    let ours = ours_in(&kept.manifest)?;
    let name = match &*ours.shown_as().name {
        "" => id.as_str(),
        name => name,
    };
    if !state.lends_to(device, id) {
        return Err(format!(
            "{command} isn't for a device in a group, since it reaches past the group's projects"
        ));
    }
    match state.drawn_for(id) {
        Some(opened_for) => Ok(opened_for),
        None if !state.has_on(id.as_str()) => Err(format!("{name} is turned off in meh")),
        None => Err(format!(
            "{name} is signed out in meh. Sign in under Settings > Extensions"
        )),
    }
}
