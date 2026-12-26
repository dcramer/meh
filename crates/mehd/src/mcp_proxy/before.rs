use super::{
    McpProxy, names,
    skills::{NAMES_BEFORE, listed::LIST},
};
use crate::{log_error, mcp::Answer, outpost::Outpost, tools::in_text};
use meh_link::servers::CONNECTORS_BEFORE;
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn taken_in(server: &str) -> BTreeSet<String> {
    match server {
        CONNECTORS_BEFORE => NAMES_BEFORE.map(str::to_owned).into(),
        _ => BTreeSet::new(),
    }
}

impl McpProxy {
    pub(super) async fn called_before(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        params: &Value,
    ) -> Option<Answer> {
        let (name, asked) = (params["name"].as_str()?, &params["arguments"]);
        let said = match name {
            LIST => {
                let kept = outpost.worker().connector_names(thread);
                let kept = log_error("couldn't read a thread's connectors", kept)?;
                if !names::are_ours_kept(&kept) {
                    return None;
                }
                Self::list_skills(outpost, thread, asked)
            }
            _ if NAMES_BEFORE.contains(&name) => {
                Box::pin(self.load_skill(outpost, thread, asked)).await
            }
            _ => return None,
        };
        let is_error = said.is_err();
        let text = said.unwrap_or_else(|why| why);
        Some(Ok(
            json!({"content": [in_text(&text)], "isError": is_error}),
        ))
    }
}
