mod on_screen;

use super::{Context, Panel, show};
use crate::{
    adapter::Reply,
    runner::{TerminalSpec, multi_runtime::thread_terminal_id},
};
use meh_daemon_common::formatting::error_string;
use meh_link::rpc::RpcError;
use meh_proto::ui::{Shown, TERMINAL_PANEL, View};
use serde_json::Value;

pub struct Terminal;

impl Panel for Terminal {
    fn id(&self) -> &'static str {
        TERMINAL_PANEL
    }

    fn name(&self) -> &'static str {
        "Terminal"
    }

    fn icon(&self) -> &'static str {
        "terminal"
    }

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown, RpcError> {
        Box::pin(async move {
            let Context {
                local_device,
                thread,
                ..
            } = context;
            let local = local_device.worker().local(thread).map_err(error_string)?;
            let has_expired = local_device
                .worker()
                .summary(thread)
                .map_err(error_string)?
                .has_expired();
            if local.removed || has_expired {
                return Ok(show(View::no_folder()));
            }
            let id = thread_terminal_id(thread);
            let environment = local_device.environment(thread, local.port);
            let habitat = local_device.worker().habitat_of(thread, &local);
            local_device
                .runtime()
                .start_terminal(TerminalSpec {
                    id: id.clone(),
                    command: vec![],
                    folder: habitat.work_dir(),
                    environment,
                    removed_env: vec![],
                })
                .await?;
            Ok(show(View::Terminal { terminal: id }))
        })
    }

    fn read<'a>(&'a self, context: Context<'a>) -> Reply<'a, String, RpcError> {
        Box::pin(async move {
            let local = context.local_device.worker().local(context.thread);
            if local.map_err(error_string)?.removed {
                return Ok(View::no_folder().to_plain_text());
            }
            let id = thread_terminal_id(context.thread);
            let replay = context.local_device.runtime().replay_terminal(&id).await?;
            let Some(replay) = replay else {
                return Ok("No shell is running here".to_owned());
            };
            let on_screen = meh_telemetry::blocking(move || on_screen::read(&replay));
            Ok(on_screen.await.map_err(error_string)?)
        })
    }
}
