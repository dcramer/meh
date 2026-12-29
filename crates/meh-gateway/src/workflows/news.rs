#[cfg(test)]
mod tests;

use super::devices;
use crate::{
    Gateway, Result, View,
    components::extensions,
    shared::{
        access::Caller,
        api::{Goes, Listener, Routes, Software},
    },
};
use meh_link::{
    api::{
        DerivedStates, Index, News, Scope,
        devices::{FollowNews, GetIndex},
        views::Place,
    },
    shared::State,
};
use meh_proto::{extension::SINCE_PAGES, id::DeviceId};
use std::time::Duration;
use tokio::{
    sync::broadcast::error::RecvError,
    time::{Instant, sleep_until},
};

const BETWEEN_WHOLE_INDEXES: Duration = Duration::from_secs(5);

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
    fn new(gateway: &Gateway, app: DeviceId, software: Software) -> Option<Self> {
        let is_an_app = gateway.with(|core| devices::app_opened(core, app, software));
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

pub async fn get_index(gateway: Gateway, caller: Caller, asked: GetIndex) -> Result<Index> {
    Ok(gateway.with(|core| {
        let mut view = core.view();
        let mut index = index_for(&mut view, &caller);
        let asked = FollowNews {
            asks_for_views: asked.asks_for_views,
            asks_for_facts: asked.asks_for_facts,
            knows_extensions: asked.knows_extensions,
        };
        as_known(&view, &mut index.state, asked);
        filter_views(&mut index.views, asked.knows_extensions);
        if asked.knows_extensions < SINCE_PAGES {
            index.pages_unread.clear();
        }
        index
    }))
}

fn index_for(view: &mut View, caller: &Caller) -> Index {
    match view.may(caller, Scope::Read) {
        true => view.for_apps(),
        false => only_its_own(view.index(), caller.device()),
    }
}

fn only_its_own(index: &Index, worker: DeviceId) -> Index {
    let threads = index.threads.iter();
    let threads = threads.filter(|(_, listed)| listed.worker == worker);
    let info = index.workers.get_key_value(&worker);
    let updates = index.updates.as_ref().map(|all| {
        let its = all.get_key_value(&worker).into_iter();
        its.map(|(id, update)| (*id, update.clone())).collect()
    });
    Index {
        state: index.state.clone(),
        threads: threads.map(|(id, its)| (*id, its.clone())).collect(),
        workers: info
            .map(|(id, info)| (*id, info.clone()))
            .into_iter()
            .collect(),
        updates,
        states: Some(DerivedStates {
            devices: [(worker, index.device(worker).into_owned())].into(),
            ..DerivedStates::default()
        }),
        knows_extensions: index.knows_extensions,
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
    let open = OpenApp::new(&gateway, client, listener.software.clone());
    Ok(Box::pin(async move {
        let _open = open;
        loop {
            let next = Instant::now() + BETWEEN_WHOLE_INDEXES;
            if !tells(&gateway, client, asked, &listener).await {
                return;
            }
            tokio::select! {
                () = sleep_until(next) => {}
                () = listener.leaves() => return,
            }
        }
    }))
}

fn as_known(view: &View, state: &mut State, asked: FollowNews) {
    if asked.asks_for_facts {
        return state.only_facts();
    }
    state.extension_facts = None;
    if !asked.asks_for_views {
        extensions::without_those_it_has(state);
    }
    extensions::as_known_to_a_client(view, state, asked.knows_extensions);
}

fn filter_views(views: &mut Option<Vec<Place>>, knows_extensions: u32) {
    if knows_extensions < SINCE_PAGES
        && let Some(views) = views
    {
        views.retain(|place| place.page.is_none());
    }
}

fn as_asked(gateway: &Gateway, mut news: News, asked: FollowNews) -> News {
    let (state, views) = match &mut news {
        News::All { index } => {
            if asked.knows_extensions < SINCE_PAGES {
                index.pages_unread.clear();
            }
            (&mut index.state, &mut index.views)
        }
        News::State { state, views, .. } => (&mut **state, views),
        _ => return news,
    };
    match asked.asks_for_facts {
        true => state.only_facts(),
        false => gateway.with(|core| as_known(&core.view(), state, asked)),
    }
    filter_views(views, asked.knows_extensions);
    news
}

async fn tells(
    gateway: &Gateway,
    client: DeviceId,
    asked: FollowNews,
    listener: &Listener<News>,
) -> bool {
    let (index, mut news) = gateway.with(|core| core.view().follow());
    let index = Box::new(index);
    let all = as_asked(gateway, News::All { index }, asked);
    if !listener.hears(&all).await {
        return false;
    }
    loop {
        let heard = news.recv().await;
        match heard {
            Ok((to, _)) if to.is_some_and(|to| to != client) => {}
            Ok((_, News::PagesUnread { .. })) if asked.knows_extensions < SINCE_PAGES => {}
            Ok((_, news))
                if listener
                    .hears(&as_asked(gateway, news.clone(), asked))
                    .await => {}
            Ok(_) | Err(RecvError::Closed) => return false,
            Err(RecvError::Lagged(_)) => return true,
        }
    }
}
