use super::{Context, Panel, show};
use crate::{
    adapter::Reply,
    runner::{TerminalSpec, everywhere::terminal_of},
    words::say,
};
use meh_link::answer::Failure;
use meh_proto::ui::{Shown, View};
use serde_json::Value;

pub struct Terminal;

impl Panel for Terminal {
    fn id(&self) -> &'static str {
        "terminal"
    }

    fn name(&self) -> &'static str {
        "Terminal"
    }

    fn icon(&self) -> &'static str {
        "terminal"
    }

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            let Context { desk, thread, .. } = context;
            let local = desk.worker().local(thread).map_err(say)?;
            if local.removed {
                let (title, text) = (
                    "No folder",
                    "It's been cleaned up. Send a message to bring it back.",
                );
                return Ok(show(View::nothing(title, text)));
            }
            let id = terminal_of(thread);
            let environment = desk.environment(thread, local.port);
            let habitat = desk.worker().habitat_of(thread, &local);
            desk.runtime()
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
}
