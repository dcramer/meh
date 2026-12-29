use crate::{
    habitat::{ExportLimits, ExportedFile},
    local_device::LocalDevice,
};
use meh_daemon_common::{
    formatting::error_string,
    mcp::Refusal,
    mcp_servers::{ServerConfig, ServerLifetime},
};
use meh_proto::id::ThreadId;
use serde::Deserialize;
use serde_json::Value;

pub const TAKES_META_KEY: &str = "tools.meh/takes";

#[derive(Default, Deserialize)]
#[serde(default)]
struct TakesMeta {
    files: Vec<String>,
    addresses: Vec<String>,
}

pub struct PreparedArguments {
    pub params: Value,
    _staged_files: Vec<ExportedFile>,
}

fn extract_string_arg<'a>(
    params: &'a mut Value,
    name: &str,
) -> Result<Option<&'a mut String>, Refusal> {
    match params["arguments"].get_mut(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value).filter(|value| !value.is_empty())),
        Some(_) => Err(format!("{name} has to be text").into()),
    }
}

pub async fn prepare_tool_arguments(
    local_device: &LocalDevice,
    thread: ThreadId,
    (config, tool): (&ServerConfig, &Value),
    mut params: Value,
) -> Result<PreparedArguments, Refusal> {
    let mut staged_files = vec![];
    if config.runs == ServerLifetime::Device {
        let meta = tool["_meta"].get(TAKES_META_KEY).cloned();
        let meta = meta.map(serde_json::from_value).transpose();
        let TakesMeta { files, addresses } = meta.map_err(error_string)?.unwrap_or_default();
        for name in files {
            let Some(path) = extract_string_arg(&mut params, &name)? else {
                continue;
            };
            let staged = local_device
                .export_file(thread, path, ExportLimits::APP)
                .await?;
            let staged = staged.map_err(|why| why.describe(path))?;
            *path = staged.path().to_string_lossy().into_owned();
            staged_files.push(staged);
        }
        for name in addresses {
            if let Some(address) = extract_string_arg(&mut params, &name)? {
                local_device.check_sandbox_url(thread, address).await?;
            }
        }
    }
    Ok(PreparedArguments {
        params,
        _staged_files: staged_files,
    })
}
