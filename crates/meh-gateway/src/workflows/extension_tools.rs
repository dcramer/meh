mod action;
mod host;
#[cfg(test)]
mod tests;

use action::ArtifactPin;
pub use action::ExtensionToolAction;

use crate::{
    Gateway, Result, View,
    base::db::json as live_json,
    components::{artifacts, connectors, extensions, permissions::is_subthread},
    now_ms,
    shared::{api::once, permissions::AnyAction},
    workflows::{
        for_agents::may_access_existing_artifact,
        permissions::ask_internal,
        views::render::{in_turn, turns},
    },
};
use axum::response::Response;
use host::{AutoToolHost, ReadOnlyToolHost, load_live_snapshot};
use meh_daemon_common::{
    mcp::{Refusal, skills},
    mcp_servers::{ServerSource, extension_tools_for},
};
use meh_extensions::{Artifact, Extension};
use meh_link::{
    api::mcp::{AskConnector, ConnectorReply},
    placement,
};
use meh_proto::{
    extension::{ExtensionId, Tool, ToolApproval, ToolTarget, ours_in},
    id::{ArtifactId, DeviceId, MessageId, ThreadId},
    thread::ThreadTarget,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::watch;
use tracing::Instrument as _;

const FROM_SANDBOXED_THREAD: &str =
    "sandboxed threads can't request permission for external actions";
const FROM_SANDBOXED_ARTIFACT: &str = "sandboxed artifacts can't be published or shared externally";
const FROM_ARCHIVED_ARTIFACT: &str = "archived artifacts can't be used here";
const FROM_UNATTENDED: &str = "an unattended automation run cannot ask for permission";
const FROM_SUBTHREAD_ARTIFACT: &str = "a subthread can't ask for permission. If this artifact is thread-scoped, promote it to the Space or Project first and ask the parent thread to request permission";
const FROM_SUBTHREAD_GENERIC: &str = "a subthread can't ask for permission. Say in your result what's needed, and the parent thread can ask";
const IS_ARCHIVED: &str = "this thread is archived";

fn runs_there(
    view: &View,
    worker: DeviceId,
    thread: ThreadId,
) -> std::result::Result<ThreadTarget, String> {
    view.still_works().map_err(|error| error.to_string())?;
    let index = view.index();
    let listed = index
        .threads
        .get(&thread)
        .filter(|listed| listed.worker == worker)
        .ok_or("this device doesn't run that thread")?;
    let target = listed.target;
    match target {
        ThreadTarget::Project(_) | ThreadTarget::Chat(_) => placement::runs(index, worker, target)?,
        ThreadTarget::Space(space) => placement::runs_space(index, worker, space)?,
    }
    Ok(target)
}

fn find_extension_tools(
    view: &View,
    worker: DeviceId,
    asked: &AskConnector,
) -> Option<(ThreadTarget, ExtensionId, Arc<str>)> {
    let target = runs_there(view, worker, asked.thread).ok()?;
    let serving = extension_tools_for(&view.index().state, target)
        .find(|serving| serving.leads() == asked.connector)?;
    let ServerSource::ExtensionTools { id, mark } = serving.source.clone() else {
        return None;
    };
    Some((target, id, mark))
}

pub async fn ask(
    gateway: &Gateway,
    worker: DeviceId,
    asked: AskConnector,
    method: &str,
    params: Value,
) -> std::result::Result<ConnectorReply, Refusal> {
    meh_daemon_common::mcp::check(&params)?;
    connectors::until_its_listed(gateway, asked.thread).await;
    let found = gateway.with(|core| find_extension_tools(&core.view(), worker, &asked));
    if let Some((target, id, mark)) = found {
        return ask_extension_tools(gateway, worker, asked, target, id, mark, method, params).await;
    }
    connectors::ask(gateway, worker, asked, method, params)
        .await
        .map(ConnectorReply::Mcp)
}

pub fn serve(
    gateway: Gateway,
    worker: DeviceId,
    mut until_out: watch::Receiver<()>,
    asked: AskConnector,
    mut message: Value,
) -> Response {
    let answers = async move {
        let is_out = async {
            let _ = until_out.changed().await;
            Err(gateway.why_its_out(worker).to_string().into())
        };
        let method = message["method"].as_str().unwrap_or_default().to_owned();
        let asks = ask(&gateway, worker, asked, &method, message["params"].take());
        let answer = tokio::select! {
            biased;
            answer = is_out => answer,
            answer = asks => answer,
        };
        let mut reply = json!({"jsonrpc": "2.0", "id": message["id"]});
        match answer {
            Ok(ConnectorReply::Mcp(result)) => reply["result"] = result,
            Ok(ConnectorReply::Permission(permission)) => {
                reply["result"] = json!({
                    "content": [{ "type": "text", "text": permission.for_the_agent }]
                });
                reply["meh_permission"] = serde_json::to_value(&permission).unwrap_or(Value::Null);
            }
            Err(why) => reply["error"] = why.to_send(),
        }
        live_json(&reply)
    };
    once(answers.in_current_span())
}

#[expect(
    clippy::too_many_arguments,
    reason = "gateway MCP dispatch passes validated route context"
)]
async fn ask_extension_tools(
    gateway: &Gateway,
    worker: DeviceId,
    asked: AskConnector,
    target: ThreadTarget,
    id: ExtensionId,
    mark: Arc<str>,
    method: &str,
    params: Value,
) -> std::result::Result<ConnectorReply, Refusal> {
    let ext_info = gateway.with(|core| -> std::result::Result<_, String> {
        let view = core.view();
        let state = &view.index().state;
        let ext_id = id.as_str();
        let kept = state
            .extensions
            .get(ext_id)
            .ok_or_else(|| "that extension isn't installed".to_owned())?;
        if !state.has_on(ext_id) || !state.uses(target, ext_id) {
            return Err("that extension isn't enabled here".to_owned());
        }
        if kept.mark != mark.as_ref() {
            return Err("that extension changed since this agent started".to_owned());
        }
        let ours = ours_in(&kept.manifest)?;
        let name = state.extension_name(ext_id);
        Ok((name, ours.tools, kept.hosts()))
    });
    let (ext_name, tools, hosts) = ext_info.map_err(Refusal::from)?;

    match method {
        "initialize" => Ok(ConnectorReply::Mcp(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": ext_name, "version": "1" },
        }))),
        "tools/list" => {
            let listed: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "inputSchema": t.input_schema,
                    })
                })
                .collect();
            Ok(ConnectorReply::Mcp(json!({ "tools": listed })))
        }
        skills::LIST => Ok(ConnectorReply::Mcp(json!({ "skills": [] }))),
        "tools/call" => {
            let tool_name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| Refusal::from("tools/call needs a tool name"))?;
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !arguments.is_object() {
                return Err(Refusal::from("tool arguments must be a JSON object"));
            }
            let tool_def = tools
                .into_iter()
                .find(|t| t.name == tool_name)
                .ok_or_else(|| Refusal::from(format!("unknown tool: {tool_name}")))?;
            call_tool(gateway, worker, asked, id, mark, tool_def, hosts, arguments).await
        }
        _ => Err(Refusal {
            code: crate::rpc::NO_METHOD,
            ..Refusal::from(format!("meh doesn't support {method}"))
        }),
    }
}

fn parse_artifact_id(arguments: &Value) -> std::result::Result<ArtifactId, Refusal> {
    let raw = arguments
        .get("artifact_id")
        .and_then(Value::as_str)
        .ok_or_else(|| Refusal::from("missing required string parameter: artifact_id"))?;
    raw.parse::<ArtifactId>()
        .map_err(|_| Refusal::from(format!("invalid artifact_id: {raw}")))
}

#[expect(
    clippy::too_many_arguments,
    reason = "tool execution carries validated gateway context"
)]
async fn call_tool(
    gateway: &Gateway,
    worker: DeviceId,
    asked: AskConnector,
    extension_id: ExtensionId,
    extension_mark: Arc<str>,
    tool_def: Tool,
    hosts: Vec<String>,
    arguments: Value,
) -> std::result::Result<ConnectorReply, Refusal> {
    match tool_def.approval {
        ToolApproval::None => {
            run_auto_tool(
                gateway,
                worker,
                asked.thread,
                extension_id,
                tool_def,
                hosts,
                arguments,
            )
            .await
        }
        ToolApproval::Always => {
            request_gated_tool(
                gateway,
                worker,
                asked,
                extension_id,
                extension_mark,
                tool_def,
                hosts,
                arguments,
            )
            .await
        }
    }
}

async fn run_auto_tool(
    gateway: &Gateway,
    worker: DeviceId,
    thread: ThreadId,
    extension_id: ExtensionId,
    tool_def: Tool,
    hosts: Vec<String>,
    arguments: Value,
) -> std::result::Result<ConnectorReply, Refusal> {
    let ext_id = extension_id.as_str().to_owned();
    let artifact_id = if tool_def.target == Some(ToolTarget::Artifact) {
        Some(parse_artifact_id(&arguments)?)
    } else {
        None
    };

    let loaded = gateway.with(|core| -> Result<_> {
        let view = core.view();
        let listed = view
            .index()
            .threads
            .get(&thread)
            .ok_or(crate::GatewayError::NoThread)?;
        if listed.summary.archived.is_some() {
            return Err(meh_link::rpc::RpcError::from(IS_ARCHIVED).into());
        }
        if let Some(art_id) = artifact_id {
            may_access_existing_artifact(view.index(), worker, thread, art_id)?;
        }
        let package = extensions::package(&view, &ext_id)
            .ok_or_else(|| meh_link::rpc::RpcError::from("that extension isn't installed"))?;
        Ok((package, listed.summary.is_sandboxed))
    });
    let (package, thread_is_sandboxed) = loaded.map_err(|err| Refusal::from(err.to_string()))?;

    let snapshot = match artifact_id {
        Some(art_id) => {
            let gw = gateway.clone();
            let eid = ext_id.clone();
            let snap = meh_telemetry::blocking(move || load_live_snapshot(&gw, art_id, &eid))
                .await
                .map_err(|err| Refusal::from(err.to_string()))?
                .map_err(|err| Refusal::from(err.to_string()))?;
            if snap.summary.archived_at_ms.is_some() {
                return Err(Refusal::from(FROM_ARCHIVED_ARTIFACT));
            }
            Some(snap)
        }
        None => None,
    };

    let is_sandboxed =
        thread_is_sandboxed || snapshot.as_ref().is_some_and(|s| s.summary.is_sandboxed);
    let artifact_arg = snapshot.as_ref().map(|snap| Artifact {
        id: snap.summary.id,
        name: snap.summary.name.clone(),
        icon: snap.summary.icon.clone(),
        version: snap.version.version,
        state_rev: snap.summary.state_rev,
        updated_at_ms: snap.summary.updated_at_ms,
        scope: snap.summary.scope.kind_str().to_owned(),
        archived: snap.summary.archived_at_ms.is_some(),
        is_sandboxed: snap.summary.is_sandboxed,
        hosts: hosts.clone(),
        saved: snap.saved.clone(),
        idempotency_key: None,
    });

    let host = Arc::new(AutoToolHost::new(
        gateway.clone(),
        ext_id.clone(),
        hosts.clone(),
        snapshot,
        is_sandboxed,
    ));
    let tool_name = tool_def.name.clone();
    let host_for_run = host.clone();
    let turn = turns(gateway).for_a_click().await;
    let ran = in_turn(turn, move || async move {
        let ext = Extension::kept(&ext_id, &package).map_err(meh_link::rpc::RpcError::from)?;
        let out = ext
            .run_tool(
                &tool_name,
                arguments,
                artifact_arg.as_ref(),
                hosts,
                None,
                |ask| {
                    let host = host_for_run.clone();
                    async move { host.answer(ask).await }
                },
            )
            .await
            .map_err(meh_link::rpc::RpcError::from)?;
        Ok(out)
    })
    .in_current_span()
    .await;

    match ran {
        Ok(out) => {
            let mut result = json!({
                "content": [{ "type": "text", "text": out.text }],
            });
            if let Some(data) = out.data {
                result["structuredContent"] = data;
            }
            Ok(ConnectorReply::Mcp(result))
        }
        Err(err) => Ok(ConnectorReply::Mcp(json!({
            "content": [{ "type": "text", "text": err.to_string() }],
            "isError": true,
        }))),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "gated tool permission request carries validated route context"
)]
async fn request_gated_tool(
    gateway: &Gateway,
    worker: DeviceId,
    asked: AskConnector,
    extension_id: ExtensionId,
    extension_mark: Arc<str>,
    tool_def: Tool,
    hosts: Vec<String>,
    arguments: Value,
) -> std::result::Result<ConnectorReply, Refusal> {
    let thread = asked.thread;
    let ext_id = extension_id.as_str().to_owned();
    let artifact_id = if tool_def.target == Some(ToolTarget::Artifact) {
        Some(parse_artifact_id(&arguments)?)
    } else {
        None
    };

    let loaded = gateway.with(|core| -> std::result::Result<_, String> {
        let view = core.view();
        let listed = view
            .index()
            .threads
            .get(&thread)
            .ok_or_else(|| "this thread is gone".to_owned())?;
        if listed.summary.archived.is_some() {
            return Err(IS_ARCHIVED.to_owned());
        }
        if listed.is_hidden_automation() {
            return Err(FROM_UNATTENDED.to_owned());
        }
        if is_subthread(&view, thread).map_err(|e| e.to_string())? {
            return Err(if artifact_id.is_some() {
                FROM_SUBTHREAD_ARTIFACT.to_owned()
            } else {
                FROM_SUBTHREAD_GENERIC.to_owned()
            });
        }
        if listed.summary.is_sandboxed {
            return Err(FROM_SANDBOXED_THREAD.to_owned());
        }
        if let Some(art_id) = artifact_id {
            may_access_existing_artifact(view.index(), worker, thread, art_id)
                .map_err(|e| e.to_string())?;
            let summary = view
                .read(|db| Ok(artifacts::load_summary(db, art_id)))
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            if summary.archived_at_ms.is_some() {
                return Err(FROM_ARCHIVED_ARTIFACT.to_owned());
            }
            if summary.is_sandboxed {
                return Err(FROM_SANDBOXED_ARTIFACT.to_owned());
            }
        }
        extensions::package(&view, &ext_id)
            .ok_or_else(|| "that extension isn't installed".to_owned())
    });
    let package = loaded.map_err(Refusal::from)?;

    let snapshot = match artifact_id {
        Some(art_id) => {
            let gw = gateway.clone();
            let eid = ext_id.clone();
            let snap = meh_telemetry::blocking(move || load_live_snapshot(&gw, art_id, &eid))
                .await
                .map_err(|err| Refusal::from(err.to_string()))?
                .map_err(|err| Refusal::from(err.to_string()))?;
            if snap.summary.is_sandboxed {
                return Err(Refusal::from(FROM_SANDBOXED_ARTIFACT));
            }
            if snap.summary.archived_at_ms.is_some() {
                return Err(Refusal::from(FROM_ARCHIVED_ARTIFACT));
            }
            Some(snap)
        }
        None => None,
    };

    let artifact_arg = snapshot.as_ref().map(|snap| Artifact {
        id: snap.summary.id,
        name: snap.summary.name.clone(),
        icon: snap.summary.icon.clone(),
        version: snap.version.version,
        state_rev: snap.summary.state_rev,
        updated_at_ms: snap.summary.updated_at_ms,
        scope: snap.summary.scope.kind_str().to_owned(),
        archived: snap.summary.archived_at_ms.is_some(),
        is_sandboxed: snap.summary.is_sandboxed,
        hosts: hosts.clone(),
        saved: snap.saved.clone(),
        idempotency_key: None,
    });

    let ro_host = Arc::new(ReadOnlyToolHost::new(snapshot.clone()));
    let tool_name = tool_def.name.clone();
    let args_for_desc = arguments.clone();
    let hosts_for_desc = hosts.clone();
    let ext_id_for_desc = ext_id.clone();
    let turn = turns(gateway).for_a_click().await;
    let prompt_hint = in_turn(turn, move || async move {
        let ext =
            Extension::kept(&ext_id_for_desc, &package).map_err(meh_link::rpc::RpcError::from)?;
        let hint = ext
            .describe_tool(
                &tool_name,
                args_for_desc,
                artifact_arg.as_ref(),
                hosts_for_desc,
                |ask| {
                    let host = ro_host.clone();
                    async move { host.answer(ask).await }
                },
            )
            .await
            .map_err(meh_link::rpc::RpcError::from)?;
        Ok(hint)
    })
    .in_current_span()
    .await;

    let prompt_hint = match prompt_hint {
        Ok(hint) => hint,
        Err(err) => {
            return Ok(ConnectorReply::Mcp(json!({
                "content": [{ "type": "text", "text": err.to_string() }],
                "isError": true,
            })));
        }
    };

    let target_artifact = snapshot.as_ref().map(|snap| {
        let include_state = prompt_hint
            .as_ref()
            .and_then(|h| h.include_state)
            .or_else(|| arguments.get("include_state").and_then(Value::as_bool))
            .unwrap_or(false);
        let now = now_ms();
        let had_active_note = snap
            .saved
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|obj| {
                obj.get("expires_at_ms")
                    .and_then(Value::as_u64)
                    .is_some_and(|exp| exp > now)
                    && obj.get("host").and_then(Value::as_str) == hosts.first().map(String::as_str)
            });
        ArtifactPin {
            artifact_id: snap.summary.id,
            pinned_version: snap.version.version,
            include_state,
            had_active_note,
        }
    });

    let random: [u8; 32] = rand::random();
    let idempotency_key: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let action = ExtensionToolAction {
        extension: extension_id,
        extension_mark: extension_mark.to_string(),
        tool: tool_def.name,
        thread,
        worker,
        arguments,
        target_artifact,
        prompt_hint,
        idempotency_key,
    };

    let call_id = asked
        .call_id
        .filter(|id| !id.is_empty() && id.len() <= 200)
        .unwrap_or_else(|| MessageId::made_at(now_ms()).to_string());

    let asked = gateway.with(|core| ask_internal(core, thread, call_id, AnyAction::new(&action)));
    let answer = asked.map_err(|err| Refusal::from(err.to_string()))?;

    Ok(ConnectorReply::Permission(answer))
}
