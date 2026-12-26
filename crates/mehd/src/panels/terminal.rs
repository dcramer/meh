mod on_screen;

use super::{Context, Panel, show};
use crate::{
    adapter::Reply,
    formatting::error_string,
    runner::{TerminalSpec, multi_runtime::thread_terminal_id},
};
use meh_link::answer::Failure;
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

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            let Context {
                outpost, thread, ..
            } = context;
            let local = outpost.worker().local(thread).map_err(error_string)?;
            let has_expired = outpost
                .worker()
                .summary(thread)
                .map_err(error_string)?
                .has_expired();
            if local.removed || has_expired {
                return Ok(show(View::no_folder()));
            }
            let id = thread_terminal_id(thread);
            let environment = outpost.environment(thread, local.port);
            let habitat = outpost.worker().habitat_of(thread, &local);
            outpost
                .runtime()
                .start_terminal(TerminalSpec {
                    id: id.clone(),
                    command: vec![],
                    folder: habitat.runs_in(),
                    environment,
                })
                .await?;
            Ok(show(View::Terminal { terminal: id }))
        })
    }

    fn read<'a>(&'a self, context: Context<'a>) -> Reply<'a, String, Failure> {
        Box::pin(async move {
            let local = context.outpost.worker().local(context.thread);
            if local.map_err(error_string)?.removed {
                return Ok(View::no_folder().in_words());
            }
            let id = thread_terminal_id(context.thread);
            let replay = context.outpost.runtime().replay_terminal(&id).await?;
            let Some(replay) = replay else {
                return Ok("No shell is running here".to_owned());
            };
            let on_screen = meh_telemetry::blocking(move || on_screen::read(&replay));
            Ok(on_screen.await.map_err(error_string)?)
        })
    }
}
