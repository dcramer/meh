use crate::shared::State;
use meh_proto::{
    extension::{Commands, ExtensionId, ours_in},
    id::ThreadId,
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};

pub const PATH: &str = "/link/door";
pub const FROM_THE_SERVICE: &str = "meh-from-the-service";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandProxyRequest {
    pub thread: ThreadId,
    pub extension: ExtensionId,
    pub command: String,
    pub mark: String,
    pub opened_for: String,
    pub url: String,
}

impl CommandProxyRequest {
    pub fn path(&self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("all of it is only text");
        format!("{PATH}?{asked}")
    }

    pub fn is_for_one_of(&self, commands: &Commands) -> bool {
        let its = commands.get(&self.command);
        its.is_some_and(|its| its.mark() == self.mark)
    }
}

pub fn is_off_there(command: &str) -> String {
    format!(
        "{command} is turned off for this project in meh. Change that under Settings > Extensions"
    )
}

pub fn opened_for(
    state: &State,
    target: impl Into<ThreadTarget>,
    id: ExtensionId,
    command: &str,
) -> Result<String, String> {
    let kept = state.extensions.get(id.as_str());
    let kept = kept.ok_or_else(|| format!("{command} was removed from meh"))?;
    ours_in(&kept.manifest)?;
    let name = state.extension_name(id.as_str());
    if state.has_on(id.as_str()) && !state.uses(target, id.as_str()) {
        return Err(is_off_there(command));
    }
    match state.drawn_for(id) {
        Some(opened_for) => Ok(opened_for),
        None if !state.has_on(id.as_str()) => Err(format!("{name} was removed from meh")),
        None => Err(format!(
            "{name} is signed out in meh. Sign in under Settings > Extensions"
        )),
    }
}
