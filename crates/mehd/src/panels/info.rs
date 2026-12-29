use super::{Context, Panel, show};
use crate::{adapter::Reply, habitat::LivesIn};
use meh_daemon_common::formatting::error_string;
use meh_link::answer::Failure;
use meh_proto::ui::{Glance, Shown, Tab, View};
use serde_json::Value;

pub struct Info;

impl Panel for Info {
    fn id(&self) -> &'static str {
        "info"
    }

    fn name(&self) -> &'static str {
        "Details"
    }

    fn icon(&self) -> &'static str {
        "info"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let megabytes = context.local_device.memory_of(context.thread) / 1_000_000;
        let uses = (megabytes > 0).then(|| Glance::new(format!("{megabytes} MB"), ""));
        Some(Tab {
            below: true,
            glance: uses,
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, _: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            let Context {
                local_device,
                thread,
                ..
            } = context;
            let local = local_device.worker().local(thread).map_err(error_string)?;
            let mut code = vec!["Branch".to_owned()];
            let folder = if local.removed {
                "Cleaned up. Send a message to bring it back.".to_owned()
            } else {
                code.extend(["Folder", "Worktree"].map(str::to_owned));
                let habitat = local_device.worker().habitat_of(thread, &local);
                habitat.runs_in().display().to_string()
            };
            let mut rows = vec![];
            if local.is_chat || local.lives_in == LivesIn::Folder {
                rows.push(("Folder".to_owned(), folder));
            } else {
                rows.push(("Branch".to_owned(), local.worktree.branch));
                rows.push(("Worktree".to_owned(), folder));
            }
            rows.extend(local.port.map(|port| ("Port".to_owned(), port.to_string())));
            Ok(show(View::Facts { rows, code }))
        })
    }
}
