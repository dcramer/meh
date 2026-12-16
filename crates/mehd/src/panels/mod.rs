mod changes;
mod files;
mod info;
pub mod preview;
mod terminal;
mod usage;

use crate::{adapter::Reply, desk::Desk};
use meh_proto::{
    id::{DeviceId, ThreadId},
    ui::{Shown, Tab, View},
};
use serde_json::Value;

pub struct Context<'a> {
    pub desk: &'a Desk,
    pub thread: ThreadId,
    pub device: Option<DeviceId>,
}

pub trait Panel: Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn badge(&self, _: &Context<'_>) -> Option<u32> {
        None
    }
    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown>;
}

const ALL: [&dyn Panel; 6] = [
    &changes::Changes,
    &terminal::Terminal,
    &preview::Preview,
    &files::Files,
    &usage::Usage,
    &info::Info,
];

pub async fn tabs(desk: &Desk, thread: ThreadId) -> Vec<Tab> {
    let desk = desk.clone();
    let tabs = tokio::task::spawn_blocking(move || {
        let tab = |panel: &&dyn Panel| Tab {
            id: panel.id().to_owned(),
            name: panel.name().to_owned(),
            badge: panel.badge(&Context {
                desk: &desk,
                thread,
                device: None,
            }),
        };
        ALL.iter().map(tab).collect()
    });
    tabs.await.unwrap_or_default()
}

pub async fn act(
    desk: &Desk,
    thread: ThreadId,
    device: Option<DeviceId>,
    id: &str,
    action: Value,
) -> Result<Shown, String> {
    let panel = ALL.iter().find(|panel| panel.id() == id);
    panel
        .ok_or("this computer's meh doesn't have that tool")?
        .act(
            Context {
                desk,
                thread,
                device,
            },
            action,
        )
        .await
}

fn show(view: View) -> Shown {
    Shown { view, toast: None }
}

fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}
