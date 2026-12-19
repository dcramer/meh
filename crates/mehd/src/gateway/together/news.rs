#[cfg(test)]
mod tests;

use super::devices;
use crate::gateway::{
    Gateway, Result, View,
    shared::{
        access::Caller,
        api::{Goes, Listener, Routes, Software},
    },
};
use meh_link::api::{
    Index, News, Scope,
    devices::{FollowNews, GetIndex},
};
use meh_proto::id::DeviceId;
use tokio::sync::broadcast::error::RecvError;

pub fn routes() -> Routes {
    Routes::default()
        .on(get_index)
        .live::<FollowNews, _, _, _>(follow_news)
}

struct OpenApp {
    gateway: Gateway,
    app: DeviceId,
}

impl OpenApp {
    fn new(
        gateway: &Gateway,
        app: DeviceId,
        software: Software,
        asked: &FollowNews,
    ) -> Option<Self> {
        let is_an_app = gateway.with(|core| devices::app_opened(core, app, software, asked));
        is_an_app.then(|| Self {
            gateway: gateway.clone(),
            app,
        })
    }
}

impl Drop for OpenApp {
    fn drop(&mut self) {
        self.gateway
            .with(|core| devices::app_closed(core, self.app));
    }
}

pub async fn get_index(gateway: Gateway, caller: Caller, _: GetIndex) -> Result<Index> {
    Ok(gateway.with(|core| index_for(&core.view(), &caller)))
}

fn index_for(view: &View, caller: &Caller) -> Index {
    let index = view.index();
    match view.may(caller, Scope::Read) {
        true => index.clone(),
        false => only_its_own(index, caller.device()),
    }
}

fn only_its_own(index: &Index, worker: DeviceId) -> Index {
    let threads = index.threads.iter();
    let threads = threads.filter(|(_, listed)| listed.worker == worker);
    let info = index.workers.get_key_value(&worker);
    let handouts = index.handouts.as_ref().map(|all| {
        let its = all.get_key_value(&worker).into_iter();
        its.map(|(id, handout)| (*id, handout.clone())).collect()
    });
    Index {
        state: index.state.clone(),
        newest: index.newest,
        threads: threads.map(|(id, its)| (*id, its.clone())).collect(),
        workers: info
            .map(|(id, info)| (*id, info.clone()))
            .into_iter()
            .collect(),
        handouts,
        ..Index::default()
    }
}

pub async fn follow_news(
    gateway: Gateway,
    caller: Caller,
    asked: FollowNews,
    listener: Listener<News>,
) -> Result<Goes> {
    let client = caller.device();
    let open = OpenApp::new(&gateway, client, listener.software.clone(), &asked);
    Ok(Box::pin(async move {
        let _open = open;
        while tells(&gateway, client, &listener).await {}
    }))
}

async fn tells(gateway: &Gateway, client: DeviceId, listener: &Listener<News>) -> bool {
    let (index, mut news) = gateway.with(|core| core.view().follow());
    let index = Box::new(index);
    if !listener.hears(&News::All { index }).await {
        return false;
    }
    loop {
        let heard = tokio::select! {
            heard = news.recv() => heard,
            () = listener.leaves() => return false,
        };
        match heard {
            Ok((to, _)) if to.is_some_and(|to| to != client) => {}
            Ok((_, news)) if listener.hears(&news).await => {}
            Ok(_) | Err(RecvError::Closed) => return false,
            Err(RecvError::Lagged(_)) => return true,
        }
    }
}
