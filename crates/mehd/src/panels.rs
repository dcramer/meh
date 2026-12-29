pub mod extension;
mod info;
pub mod preview;
pub mod pull_request;
pub mod reading;
mod terminal;

use crate::{adapter::Reply, local_device::LocalDevice};
use meh_link::rpc::RpcError;
use meh_proto::{
    id::{DeviceId, ThreadId},
    ui::{Shown, Tab, View},
};
use serde_json::Value;

pub struct Context<'a> {
    pub local_device: &'a LocalDevice,
    pub thread: ThreadId,
    pub device: Option<DeviceId>,
    pub at: Value,
}

pub trait Panel: Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn icon(&self) -> &'static str;
    fn tab(&self, _: &Context<'_>, tab: Tab) -> Option<Tab> {
        Some(tab)
    }
    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, RpcError>;
    fn read<'a>(&'a self, context: Context<'a>) -> Reply<'a, String, RpcError> {
        Box::pin(async move { Ok(self.act(context, Value::Null).await?.view.to_plain_text()) })
    }
}

const ALL: [&dyn Panel; 4] = [
    &pull_request::PullRequest,
    &terminal::Terminal,
    &preview::Preview,
    &info::Info,
];

pub async fn tabs(local_device: &LocalDevice, thread: ThreadId) -> Vec<Tab> {
    let local_device = local_device.clone();
    let tabs = meh_telemetry::blocking(move || {
        let context = Context {
            local_device: &local_device,
            thread,
            device: None,
            at: Value::Null,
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
    local_device: &LocalDevice,
    (thread, device): (ThreadId, Option<DeviceId>),
    id: &str,
    action: Value,
    at: Value,
) -> Result<Shown, RpcError> {
    let panel = ALL.iter().find(|panel| panel.id() == id);
    panel
        .ok_or("this device's meh doesn't have that tool")?
        .act(
            Context {
                local_device,
                thread,
                device,
                at,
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
