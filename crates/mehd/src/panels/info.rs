use super::{Context, Panel, show};
use crate::adapter::Reply;
use crate::desk::Desk;
use crate::words::say;
use meh_link::answer::Failure;
use meh_proto::{
    id::ThreadId,
    ui::{Glance, Shown, Tab, View},
};
use serde_json::Value;

pub struct Info;

impl Panel for Info {
    fn id(&self) -> &'static str {
        "info"
    }

    fn name(&self) -> &'static str {
        "Info"
    }

    fn icon(&self) -> &'static str {
        "info"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let megabytes = context.desk.memory_of(context.thread) / 1_000_000;
        let uses = (megabytes > 0).then(|| Glance::new(format!("{megabytes} MB"), ""));
        Some(Tab {
            below: true,
            glance: uses,
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            let Context { desk, thread, .. } = context;
            if action["do"] == "stop" {
                stop_its_tasks(desk, thread).await;
                crate::processes::stop_soon(thread).await;
                desk.has_stopped_all_of(thread);
            }
            let summary = desk.worker().summary(thread).map_err(say)?;
            let local = desk.worker().local(thread).map_err(say)?;
            let state = desk.state();
            let profile = state.profiles.get(&summary.profile);
            let profile = profile.map_or_else(|| "Removed".to_owned(), |it| it.name.clone());
            let mut code = vec!["Branch".to_owned()];
            let folder = if local.removed {
                "Cleaned up. Send a message to bring it back.".to_owned()
            } else {
                code.extend(["Folder", "Worktree"].map(str::to_owned));
                local.worktree.path.display().to_string()
            };
            let mut rows = vec![];
            if local.is_chat {
                rows.push(("Folder".to_owned(), folder));
            } else {
                rows.push(("Branch".to_owned(), local.worktree.branch));
                rows.push(("Worktree".to_owned(), folder));
            }
            rows.push(("Profile".to_owned(), profile));
            rows.extend(local.port.map(|port| ("Port".to_owned(), port.to_string())));
            Ok(show(View::Facts { rows, code }))
        })
    }
}

async fn stop_its_tasks(desk: &Desk, thread: ThreadId) {
    let tasks = desk
        .worker()
        .summary(thread)
        .map(|summary| summary.background);
    for task in tasks.unwrap_or_default() {
        if let Err(why) = desk.worker().stop_task(thread, task.id).await {
            tracing::warn!("the agent didn't stop its task: {why}");
        }
    }
}
