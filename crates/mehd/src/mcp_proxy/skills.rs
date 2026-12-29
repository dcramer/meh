mod answer;
pub mod listed;
mod wanted;

use super::{McpProxy, ServerTarget};
use crate::{
    formatting::error_string,
    local_device::{
        LocalDevice,
        skills::{offered::Offered, storage::SkillFile},
    },
    packs::copy::Copy,
};
use meh_proto::id::ThreadId;
use serde_json::Value;
use std::{io, time::Duration};
use tokio::time::timeout;

pub const TOOL: &str = "skill_load";
pub const NAMES_BEFORE: [&str; 2] = [TOOL, "skill_read"];
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const LOOKS_WITHIN: Duration = Duration::from_secs(10);
const TOOK_TOO_LONG: &str = "it took too long to get it. Try again";

async fn loads(
    local_device: &LocalDevice,
    thread: ThreadId,
    its: &Offered,
) -> Result<Copy, String> {
    let copy = local_device.copy_of(&its.is).await?;
    if let Some(serving) = its
        .serving
        .as_ref()
        .filter(|its| !its.runs_through_gateway())
    {
        let (its, target) = (local_device.clone(), ServerTarget::for_config(serving));
        local_device.mcp_proxy().spawn_tracked(thread, async move {
            its.mcp_proxy()
                .get_capabilities(&its, thread, &target)
                .await
                .map(drop)
        });
    }
    Ok(copy)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LoadAsked {
    #[serde(default)]
    skill: String,
}

fn asked_for(arguments: &Value) -> Result<String, String> {
    let arguments = match arguments {
        Value::Null => serde_json::json!({}),
        other => other.clone(),
    };
    let parsed: LoadAsked = serde_json::from_value(arguments).map_err(|e| e.to_string())?;
    let skill = parsed.skill.trim().trim_start_matches(['$', '/']);
    Ok(skill.to_owned())
}

impl McpProxy {
    pub fn list_skills(
        local_device: &LocalDevice,
        thread: ThreadId,
        asked: &Value,
    ) -> Result<String, String> {
        let project = local_device.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        listed::told(&local_device.skills_offered(project), asked)
    }

    pub async fn load_skill(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        asked: &Value,
    ) -> Result<String, String> {
        let asked = asked_for(asked)?;
        let asked = asked.as_str();
        let project = local_device.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        let offers = || local_device.skill_offered_as(project, asked);
        let loads = async {
            let mut offered = offers();
            while let Some(its) = offered {
                let loaded = loads(local_device, thread, &its).await;
                offered = offers();
                if offered.as_ref() == Some(&its) {
                    return loaded.map(|loaded| Some((its, loaded)));
                }
            }
            Ok(None)
        };
        let loaded = timeout(ANSWERS_WITHIN, Box::pin(loads)).await;
        let loaded: Result<_, String> = loaded.map_err(|_| TOOK_TOO_LONG)?;
        let Some((offered, copy)) = loaded? else {
            return Err(Box::pin(self.asks_for(local_device, thread, asked)).await);
        };
        let local_device = local_device.clone();
        let tells = meh_telemetry::blocking(move || {
            let files = copy.files().iter();
            let files: Vec<_> = files
                .map(|(path, its)| SkillFile {
                    path,
                    content: &its.content.0,
                    executable: its.is_program || its.content.0.starts_with(b"#!"),
                })
                .collect();
            let place = local_device.materialize_skill(thread, &offered, &files)?;
            io::Result::Ok(answer::told(&offered.from(), &place, &files))
        });
        tells.await.map_err(error_string)?.map_err(error_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_skill_is_found_as_its_written_in_a_message_too() {
        for asked in ["a:b", " $a:b", "/a:b "] {
            assert_eq!(asked_for(&json!({"skill": asked})).unwrap(), "a:b");
        }
        assert_eq!(asked_for(&json!({})).unwrap(), "");
    }
}
