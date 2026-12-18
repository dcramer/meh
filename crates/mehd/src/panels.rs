mod changes;
mod files;
mod info;
pub mod preview;
mod pull_request;
mod terminal;
mod usage;

use crate::{adapter::Reply, desk::Desk};
use meh_link::answer::Failure;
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
    fn icon(&self) -> &'static str;
    fn tab(&self, _: &Context<'_>, tab: Tab) -> Option<Tab> {
        Some(tab)
    }
    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure>;
}

const ALL: [&dyn Panel; 7] = [
    &changes::Changes,
    &pull_request::PullRequest,
    &terminal::Terminal,
    &preview::Preview,
    &files::Files,
    &usage::Usage,
    &info::Info,
];

pub async fn tabs(desk: &Desk, thread: ThreadId) -> Vec<Tab> {
    let desk = desk.clone();
    let tabs = meh_telemetry::blocking(move || {
        let context = Context {
            desk: &desk,
            thread,
            device: None,
        };
        let tab = |panel: &&dyn Panel| {
            let tab = Tab {
                id: panel.id().to_owned(),
                name: panel.name().to_owned(),
                icon: panel.icon().to_owned(),
                ..Tab::default()
            };
            panel.tab(&context, tab)
        };
        ALL.iter().filter_map(tab).collect()
    });
    tabs.await.unwrap_or_default()
}

pub async fn act(
    desk: &Desk,
    thread: ThreadId,
    device: Option<DeviceId>,
    id: &str,
    action: Value,
) -> Result<Shown, Failure> {
    let panel = ALL.iter().find(|panel| panel.id() == id);
    panel
        .ok_or("this device's meh doesn't have that tool")?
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

fn plural(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}
