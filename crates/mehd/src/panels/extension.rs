use crate::desk::Desk;
use meh_link::{
    answer::{Failure, FailureKind},
    api::{ask, views::Inside},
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

async fn tried(desk: &Desk, thread: ThreadId) -> Option<Drawn> {
    let trying = desk.worker().summary(thread).ok()?.trying?;
    let package = desk.package_in(thread, &trying.folder).await.ok()?;
    let ours = ours_in(&package.manifest).ok()?;
    Some(Drawn {
        id: own_id(&package.name().ok()?),
        name: ours.tab().name.clone(),
    })
}

pub async fn all(desk: &Desk, thread: ThreadId) -> Vec<Drawn> {
    let tried = tried(desk, thread).await;
    let kept = desk.state().views(&BTreeMap::new()).into_iter();
    let is_tried = |id: &str| tried.as_ref().is_some_and(|its| its.id == id);
    let kept = kept.filter(|its| its.inside == Inside::Thread && !is_tried(&its.extension));
    let kept = kept.map(|its| Drawn {
        id: its.extension,
        name: its.name,
    });
    let mut all: Vec<_> = kept.collect();
    all.extend(tried);
    all
}

pub fn not_from_the_gateway(why: Failure) -> Failure {
    match why.kind {
        FailureKind::TooOld => {
            let words = "your gateway's meh needs an update first";
            Failure::new(FailureKind::TooOld, words)
        }
        _ => why,
    }
}

pub async fn read(desk: &Desk, thread: ThreadId, panel: &str) -> Result<String, String> {
    let panel = panel.to_owned();
    let read = desk.ask(ask::ReadPanel { thread, panel }).await;
    read.map_err(|why| not_from_the_gateway(why).words)
}
