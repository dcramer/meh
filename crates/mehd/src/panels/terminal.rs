//! A shell in the thread's folder.

use super::{Context, Panel, say, show};
use crate::{adapter::Reply, terminal::Start};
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

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown> {
        Box::pin(async move {
            let Context { desk, thread, .. } = context;
            let local = desk.worker().local(thread).map_err(say)?;
            if local.removed {
                let (title, text) = ("No folder", "It was cleaned up. A message brings it back.");
                return Ok(show(View::Nothing {
                    title: title.into(),
                    text: text.into(),
                }));
            }
            // One per thread, shared by every app (GW7).
            let id = format!("thread-{thread}");
            let environment = desk.environment(thread, local.port);
            let folder = &local.worktree.path;
            desk.terminals().start(
                &id,
                &Start {
                    command: &[],
                    folder,
                    environment: &environment,
                },
            )?;
            Ok(show(View::Terminal { terminal: id }))
        })
    }
}
