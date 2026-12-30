use crate::local_device::LocalDevice;
use meh_link::{
    api::{views::Inside, worker_rpc},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    extension::{ours_in, own_id},
    id::ThreadId,
};
use std::collections::BTreeMap;

pub struct Drawn {
    pub id: String,
    pub name: String,
}

async fn tried(local_device: &LocalDevice, thread: ThreadId) -> Option<Drawn> {
    let trying = local_device.worker().summary(thread).ok()?.trying?;
    let package = local_device.package_in(thread, &trying.folder).await.ok()?;
    let ours = ours_in(&package.manifest).ok()?;
    Some(Drawn {
        id: own_id(&package.name().ok()?),
        name: ours.tab().name.clone(),
    })
}

pub async fn all(local_device: &LocalDevice, thread: ThreadId) -> Vec<Drawn> {
    let tried = tried(local_device, thread).await;
    let kept = local_device.state().views(&BTreeMap::new()).into_iter();
    let is_tried = |id: &str| tried.as_ref().is_some_and(|its| its.id == id);
    let kept = kept.filter(|its| its.inside == Inside::Thread && !is_tried(&its.extension));
    let target = local_device.worker().target(thread).ok();
    let state = local_device.state();
    let is_shown = |id: &str| target.is_none_or(|it| state.panel_resources(id, it).is_some());
    let kept = kept.filter(|its| is_shown(&its.extension));
    let kept = kept.map(|its| Drawn {
        id: its.extension,
        name: its.name,
    });
    let mut all: Vec<_> = kept.collect();
    all.extend(tried);
    all
}

pub fn not_from_the_gateway(why: RpcError) -> RpcError {
    match why.kind {
        RpcErrorKind::TooOld => {
            let words = "your gateway's meh needs an update first";
            RpcError::new(RpcErrorKind::TooOld, words)
        }
        _ => why,
    }
}

pub async fn read(
    local_device: &LocalDevice,
    thread: ThreadId,
    panel: &str,
) -> Result<String, String> {
    let panel = panel.to_owned();
    let read = local_device
        .ask(worker_rpc::ReadPanel { thread, panel })
        .await;
    read.map_err(|why| not_from_the_gateway(why).words)
}
