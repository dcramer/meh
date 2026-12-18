use super::{Context, Panel, show};
use crate::words::say;
use crate::{adapter::Reply, terminal::Start};
use meh_link::answer::Failure;
use meh_proto::ui::{Glance, Shown, Tab, View};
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

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let worker = context.desk.worker();
        let is_here = worker
            .local(context.thread)
            .is_ok_and(|local| !local.removed);
        let running = worker.summary(context.thread).map(|it| it.background);
        let running = running.unwrap_or_default();
        let glance = match running.as_slice() {
            [] => Glance::new("", "A shell in its folder"),
            [first, ..] => Glance::new(format!("{} running", running.len()), &first.subject),
        };
        Some(Tab {
            glance: is_here.then_some(glance),
            ..tab
        })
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
                return Ok(show(View::Nothing {
                    title: title.into(),
                    text: text.into(),
                }));
            }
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
