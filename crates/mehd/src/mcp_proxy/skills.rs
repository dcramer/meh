mod answer;
pub mod listed;
mod wanted;

use super::{McpProxy, ServerTarget};
use crate::{
    formatting::error_string,
    outpost::{
        Outpost,
        skills::{kept::File, offered::Offered},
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

async fn loads(outpost: &Outpost, thread: ThreadId, its: &Offered) -> Result<Copy, String> {
    let copy = outpost.copy_of(&its.is).await?;
    if let Some(serving) = its
        .serving
        .as_ref()
        .filter(|its| !its.runs_through_gateway())
    {
        let (its, target) = (outpost.clone(), ServerTarget::for_config(serving));
        outpost.mcp_proxy().spawn_tracked(thread, async move {
            its.mcp_proxy()
                .get_capabilities(&its, thread, &target)
                .await
                .map(drop)
        });
    }
    Ok(copy)
}

fn asked_for(arguments: &Value) -> &str {
    let skill = arguments["skill"].as_str().unwrap_or_default().trim();
    skill.trim_start_matches(['$', '/'])
}

impl McpProxy {
    pub fn list_skills(
        outpost: &Outpost,
        thread: ThreadId,
        asked: &Value,
    ) -> Result<String, String> {
        let project = outpost.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        Ok(listed::told(&outpost.skills_offered(project), asked))
    }

    pub async fn load_skill(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        asked: &Value,
    ) -> Result<String, String> {
        let asked = asked_for(asked);
        let project = outpost.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        let offers = || outpost.skill_offered_as(project, asked);
        let loads = async {
            let mut offered = offers();
            while let Some(its) = offered {
                let loaded = loads(outpost, thread, &its).await;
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
            return Err(Box::pin(self.asks_for(outpost, thread, asked)).await);
        };
        let outpost = outpost.clone();
        let tells = meh_telemetry::blocking(move || {
            let files = copy.files().iter();
            let files: Vec<_> = files
                .map(|(path, its)| File {
                    path,
                    content: &its.content.0,
                    runs: its.is_program || its.content.0.starts_with(b"#!"),
                })
                .collect();
            let place = outpost.lays_out(thread, &offered, &files)?;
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
            assert_eq!(asked_for(&json!({"skill": asked})), "a:b");
        }
        assert_eq!(asked_for(&json!({})), "");
    }
}
