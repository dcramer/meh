mod answer;
pub mod listed;
mod wanted;

use super::{At, Proxy};
use crate::{
    connectors::given::Given,
    desk::{
        Desk,
        skills::{kept::File, offered::Offered},
    },
    mcp::{
        Answer,
        skills::{SHEET, SKILLS, Whole},
    },
    packs::sum_of,
    words::say,
};
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::{io, time::Duration};
use tokio::time::timeout;

pub const TOOL: &str = "skill_load";
pub const NAMES: [&str; 2] = [TOOL, "skill_read"];
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const LOOKS_WITHIN: Duration = Duration::from_secs(10);
const TOOK_TOO_LONG: &str = "it took too long to get it. Try again";
const NOT_IN_ITS_REPOSITORY: &str = "its repository doesn't have that skill any more";

type Files = Vec<(String, Vec<u8>, bool)>;

pub fn tool() -> Value {
    json!({
        "name": TOOL,
        "description": "Get a skill before you follow it. Call it when a skill says so, or when \
                        a skill, a connector or the person names one you don't have. You get its \
                        instructions, and a folder with all its files.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "skill": {
                    "type": "string",
                    "description": "Its whole name, such as sentry:debug-issue, or its \
                                    connector and address, such as \
                                    sentry:skill://debug-issue/SKILL.md",
                },
            },
            "required": ["skill"],
        },
        "annotations": {"readOnlyHint": true},
    })
}

pub fn are_in(can: &Value) -> bool {
    can["extensions"][SKILLS].is_object()
}

const NOT_THERE: &str = "nobody has said yes to it";

async fn loads(desk: &Desk, thread: ThreadId, given: &Given) -> Result<(String, Whole), String> {
    let Given {
        serving, uri, is, ..
    } = given;
    let is_a_service = serving.is_a_service();
    let known = desk.connectors().learned(serving);
    let here = known.filter(|_| !is_a_service).and_then(|known| {
        let mut all = known.skills.iter();
        all.find(|its| its.uri == *uri)?.sum()
    });
    let mut sums: Vec<_> = is.sums.iter().collect();
    sums.sort_by_key(|sum| here.as_ref() != Some(*sum));
    let mut whole = Err(NOT_THERE.to_owned());
    for sum in sums {
        whole = desk.whole_skill(serving, sum).await;
        if let Ok(whole) = whole {
            if !is_a_service {
                let (its, at) = (desk.clone(), At::of(serving));
                desk.proxy().works(thread, async move {
                    its.proxy().learned(&its, thread, &at).await.map(drop)
                });
            }
            return Ok((sum.clone(), whole));
        }
    }
    whole.map(|whole| (String::new(), whole))
}

async fn files_of(
    desk: &Desk,
    thread: ThreadId,
    offered: &Offered,
) -> Result<(String, Files), String> {
    match offered {
        Offered::Repository(its) => {
            let mut pack = desk.pack_with(its).await?;
            let files = pack.skills.remove(&its.name).ok_or(NOT_IN_ITS_REPOSITORY)?;
            let sum = sum_of(&serde_json::to_vec(&files).map_err(say)?);
            let files = files.into_iter();
            let files = files.map(|(path, file)| (path, file.content.0, file.is_program));
            Ok((sum, files.collect()))
        }
        Offered::Connector(given) => {
            let (sum, whole) = loads(desk, thread, given).await?;
            let files = whole.files();
            let files = files.map(|(path, content)| (path.to_owned(), content.to_vec(), false));
            Ok((sum, files.collect()))
        }
    }
}

fn asked_for(arguments: &Value) -> &str {
    let skill = arguments["skill"].as_str().unwrap_or_default().trim();
    skill.trim_start_matches(['$', '/'])
}

impl Proxy {
    pub(super) async fn load_skill(&self, desk: &Desk, thread: ThreadId, params: &Value) -> Answer {
        let asked = asked_for(&params["arguments"]);
        let (text, is_error) = match self.loads_skill(desk, thread, asked).await {
            Ok(words) => (words, false),
            Err(why) => (why, true),
        };
        Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
    }

    pub(super) fn list_skills(desk: &Desk, thread: ThreadId, params: &Value) -> Answer {
        let project = desk.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        let text = listed::told(&desk.skills_offered(project), &params["arguments"]);
        Ok(json!({"content": [{"type": "text", "text": text}]}))
    }

    async fn loads_skill(
        &self,
        desk: &Desk,
        thread: ThreadId,
        asked: &str,
    ) -> Result<String, String> {
        let project = desk.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        let offers = || desk.skill_offered_as(project, asked);
        let loads = async {
            let mut offered = offers();
            while let Some(its) = offered {
                let loaded = files_of(desk, thread, &its).await;
                offered = offers();
                if offered.as_ref() == Some(&its) {
                    return loaded.map(|loaded| Some((its, loaded)));
                }
            }
            Ok(None)
        };
        let loaded = timeout(ANSWERS_WITHIN, Box::pin(loads)).await;
        let loaded: Result<_, String> = loaded.map_err(|_| TOOK_TOO_LONG)?;
        let Some((offered, (sum, files))) = loaded? else {
            return Err(Box::pin(self.asks_for(desk, thread, asked)).await);
        };
        let desk = desk.clone();
        let tells = meh_telemetry::blocking(move || {
            let files: Vec<_> = files
                .iter()
                .map(|(path, content, is_program)| File {
                    path,
                    content,
                    runs: *is_program || content.starts_with(b"#!"),
                })
                .collect();
            let place = desk.lays_out(thread, &offered, &sum, &files)?;
            io::Result::Ok(answer::told(&offered.from(), &place, &files))
        });
        tells.await.map_err(say)?.map_err(say)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_is_found_as_its_written_in_a_message_too() {
        for asked in ["a:b", " $a:b", "/a:b "] {
            assert_eq!(asked_for(&json!({"skill": asked})), "a:b");
        }
        assert_eq!(asked_for(&json!({})), "");
    }
}
