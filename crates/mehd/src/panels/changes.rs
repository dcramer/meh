use super::{Context, Panel, plural, show};
use crate::words::say;
use crate::{adapter::Reply, worktree};
use meh_link::answer::Failure;
use meh_proto::{
    content::Block,
    ui::{Button, Glance, Row, Shown, Tab, View},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub struct Changes;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Action {
    Diff { path: String },
    Open,
}

impl Panel for Changes {
    fn id(&self) -> &'static str {
        "changes"
    }

    fn name(&self) -> &'static str {
        "Changes"
    }

    fn icon(&self) -> &'static str {
        "diff"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let local = context.desk.worker().local(context.thread).ok();
        let local = local.filter(|local| !local.removed);
        let files = local.and_then(|local| worktree::changes(&local.worktree).ok());
        let files = files.filter(|files| !files.is_empty());
        Some(Tab {
            badge: files.as_ref().map(|files| files.len() as u32),
            glance: files.map(|files| Glance {
                counts: Some((
                    files.iter().map(|file| file.added).sum(),
                    files.iter().map(|file| file.removed).sum(),
                )),
                ..Glance::new("", plural(files.len(), "file"))
            }),
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            if action.is_null() {
                return overview(&context).await.map(show);
            }
            match serde_json::from_value(action).map_err(say)? {
                Action::Diff { path } => diff(&context, &path).await.map(show),
                Action::Open => {
                    let text =
                        "Commit what's left, then open a pull request with meh's pr_open tool.";
                    let Context {
                        desk,
                        thread,
                        device,
                    } = context;
                    let sent = desk.worker().send(thread, vec![Block::text(text)], device);
                    sent.await.map_err(say)?;
                    overview(&context).await.map(show)
                }
            }
        })
    }
}

async fn diff(context: &Context<'_>, path: &str) -> Result<View, Failure> {
    let tree = context
        .desk
        .worker()
        .local(context.thread)
        .map_err(say)?
        .worktree;
    let name = path.to_owned();
    let text = meh_telemetry::blocking(move || worktree::diff(&tree, &name)).await;
    let text = text.map_err(say)?.map_err(say)?;
    Ok(View::Diff {
        path: path.to_owned(),
        text,
    })
}

async fn overview(context: &Context<'_>) -> Result<View, Failure> {
    let Context { desk, thread, .. } = *context;
    let local = desk.worker().local(thread).map_err(say)?;
    if local.removed {
        let (title, text) = (
            "No folder",
            "It's been cleaned up. Send a message to bring it back.",
        );
        return Ok(View::Nothing {
            title: title.into(),
            text: text.into(),
        });
    }
    let files = meh_telemetry::blocking(move || worktree::changes(&local.worktree));
    let files = files.await.map_err(say)?.map_err(say)?;
    if files.is_empty() {
        let (title, text) = ("No changes yet", "Files the agent edits show up here.");
        return Ok(View::Nothing {
            title: title.into(),
            text: text.into(),
        });
    }
    let rows = files.iter().map(|file| Row {
        title: file.path.clone(),
        mono: true,
        counts: Some((file.added, file.removed)),
        open: Some(json!({"do": "diff", "path": file.path})),
        ..Row::default()
    });
    let rows = rows.collect();
    let mut children = vec![View::Rows { rows }];
    if desk.worker().summary(thread).map_err(say)?.pr.is_none() {
        let open = Button::new("Open a pull request", json!({"do": "open"})).primary();
        let buttons = vec![open];
        children.insert(0, View::Buttons { buttons });
    }
    Ok(View::Column { children })
}
