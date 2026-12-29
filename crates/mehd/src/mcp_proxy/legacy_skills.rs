use super::{
    McpProxy, names,
    skills::{NAMES_BEFORE, listed::LIST},
};
use crate::{local_device::LocalDevice, log_error, tools::in_text};
use meh_daemon_common::mcp::Answer;
use meh_link::servers::CONNECTORS_BEFORE;
use meh_proto::id::ThreadId;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn reserved_tool_names(server: &str) -> BTreeSet<String> {
    match server {
        CONNECTORS_BEFORE => NAMES_BEFORE.map(str::to_owned).into(),
        _ => BTreeSet::new(),
    }
}

impl McpProxy {
    pub(super) async fn handle_legacy_skill_call(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        params: &Value,
    ) -> Option<Answer> {
        let (name, arguments) = (params["name"].as_str()?, &params["arguments"]);
        let result = match name {
            LIST => {
                let kept = local_device.worker().connector_names(thread);
                let kept = log_error("couldn't read a thread's connectors", kept)?;
                if !names::are_ours_kept(&kept) {
                    return None;
                }
                Self::list_skills(local_device, thread, arguments)
            }
            _ if NAMES_BEFORE.contains(&name) => {
                let mut arguments = arguments.clone();
                if name == "skill_read"
                    && let Some(map) = arguments.as_object_mut()
                {
                    map.remove("files");
                    map.remove("file");
                }
                Box::pin(self.load_skill(local_device, thread, &arguments)).await
            }
            _ => return None,
        };
        let is_error = result.is_err();
        let text = result.unwrap_or_else(|why| why);
        Some(Ok(
            json!({"content": [in_text(&text)], "isError": is_error}),
        ))
    }
}
