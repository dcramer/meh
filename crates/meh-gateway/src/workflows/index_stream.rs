mod hidden_spaces;
#[cfg(test)]
mod tests;

use super::devices;
use crate::{
    Gateway, Result, View,
    components::extensions,
    shared::{
        access::Caller,
        api::{Goes, Listener, Routes, Software},
        legacy_chats, space_clients,
    },
};
pub(crate) use hidden_spaces::HiddenSpaces;
use meh_link::{
    api::{
        DerivedStates, Index, News, Scope,
        devices::{DeviceState, FollowNews, GetIndex},
        views::Place,
    },
    pairing::DeviceKind,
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
    knows_spaces: bool,
}

impl OpenApp {
    fn new(
        gateway: &Gateway,
        app: DeviceId,
        software: Software,
        knows_spaces: bool,
    ) -> Option<Self> {
        let is_an_app = gateway.with(|core| {
            let is_an_app = devices::app_opened(core, app, software);
            if is_an_app {
                space_clients::stream_opened(&mut core.view(), app, knows_spaces);
            }
            is_an_app
        });
        is_an_app.then(|| Self {
            gateway: gateway.clone(),
            app,
            knows_spaces,
        })
    }
}

impl Drop for OpenApp {
    fn drop(&mut self) {
        self.gateway.with(|core| {
            space_clients::stream_closed(&mut core.view(), self.app, self.knows_spaces);
            devices::app_closed(core, self.app);
        });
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
            knows_spaces: asked.knows_spaces,
            knows_chats: asked.knows_chats,
            knows_artifacts: asked.knows_artifacts,
            knows_global_artifacts: asked.knows_global_artifacts,
            knows_automations: asked.knows_automations,
            knows_client_scopes: asked.knows_client_scopes,
        };
        if !asked.knows_spaces {
            HiddenSpaces::default().remove_from(&mut index);
        }
        if !asked.knows_artifacts {
            index.artifacts.clear();
        } else if !asked.knows_global_artifacts {
            index
                .artifacts
                .retain(|_, summary| summary.scope != meh_proto::artifact::ArtifactScope::Global);
        }
        if !asked.knows_automations {
            index.automations.clear();
            index.automation_findings.clear();
        }
        as_known(&view, &mut index.state, asked);
        filter_views(&mut index.views, asked.knows_extensions);
        if asked.knows_extensions < SINCE_PAGES {
            index.pages_unread.clear();
        }
        if !asked.knows_chats {
            index.chats_to_projects();
        }
        if !asked.knows_client_scopes {
            filter_index_switches(&mut index);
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
    let spaces = index.spaces.iter();
    let spaces = spaces.filter(|(_, its)| its.owner_device_id == worker);
    let info = index.workers.get_key_value(&worker);
    let updates = index.updates.as_ref().map(|all| {
        let its = all.get_key_value(&worker).into_iter();
        its.map(|(id, update)| (*id, update.clone())).collect()
    });
    Index {
        state: index.state.clone(),
        threads: threads.map(|(id, its)| (*id, its.clone())).collect(),
        spaces: spaces.map(|(id, its)| (*id, its.clone())).collect(),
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
        knows_chats: index.knows_chats,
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
    let software = listener.software.clone();
    let open = OpenApp::new(&gateway, client, software, asked.knows_spaces);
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

fn filter_device_switches(state: &State, device: DeviceId, its: &mut DeviceState) {
    match state.devices.get(&device).map(|device| device.kind) {
        Some(DeviceKind::App) => its.switches.clear(),
        Some(DeviceKind::Phone) => its.switches.retain(|scope, _| *scope == Scope::Manage),
        _ => {}
    }
}

fn filter_index_switches(index: &mut Index) {
    if let Some(states) = &mut index.states {
        for (&id, its) in &mut states.devices {
            filter_device_switches(&index.state, id, its);
        }
    }
}

fn as_asked(gateway: &Gateway, news: News, asked: FollowNews) -> News {
    let mut news = with_extensions_as_known(gateway, news, asked);
    if !asked.knows_chats {
        news.chats_to_projects(&legacy_chats::chat_ids(gateway));
    }
    if !asked.knows_client_scopes {
        match &mut news {
            News::All { index } => filter_index_switches(index),
            News::DeviceIs {
                device,
                state: Some(state),
            } => gateway.with(|core| {
                filter_device_switches(&core.view().index().state, *device, state);
            }),
            _ => {}
        }
    }
    news
}

fn with_extensions_as_known(gateway: &Gateway, mut news: News, asked: FollowNews) -> News {
    let (state, views) = match &mut news {
        News::All { index } => {
            if asked.knows_extensions < SINCE_PAGES {
                index.pages_unread.clear();
            }
            if !asked.knows_artifacts {
                index.artifacts.clear();
            } else if !asked.knows_global_artifacts {
                index.artifacts.retain(|_, summary| {
                    summary.scope != meh_proto::artifact::ArtifactScope::Global
                });
            }
            if !asked.knows_automations {
                index.automations.clear();
                index.automation_findings.clear();
            }
            (&mut index.state, &mut index.views)
        }
        News::State { state, views, .. } => (&mut **state, views),
        News::Artifact { summary, .. }
            if !asked.knows_global_artifacts
                && summary
                    .as_ref()
                    .is_some_and(|s| s.scope == meh_proto::artifact::ArtifactScope::Global) =>
        {
            *summary = None;
            return news;
        }
        _ => return news,
    };
    gateway.with(|core| as_known(&core.view(), state, asked));
    filter_views(views, asked.knows_extensions);
    news
}

async fn tells(
    gateway: &Gateway,
    client: DeviceId,
    asked: FollowNews,
    listener: &Listener<News>,
) -> bool {
    let (mut index, mut news) = gateway.with(|core| core.view().follow());
    let mut hidden = (!asked.knows_spaces).then(HiddenSpaces::default);
    if let Some(hidden) = &mut hidden {
        hidden.remove_from(&mut index);
    }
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
            Ok((_, News::Artifact { .. })) if !asked.knows_artifacts => {}
            Ok((
                _,
                News::Artifact {
                    artifact,
                    summary: Some(summary),
                },
            )) if !asked.knows_global_artifacts
                && summary.scope == meh_proto::artifact::ArtifactScope::Global =>
            {
                let gone = News::Artifact {
                    artifact,
                    summary: None,
                };
                if !listener.hears(&gone).await {
                    return false;
                }
            }
            Ok((_, News::Automation { .. } | News::AutomationFinding { .. }))
                if !asked.knows_automations => {}
            Ok((_, News::Alert { thread, .. }))
                if !asked.knows_automations
                    && gateway.with(|core| {
                        core.view()
                            .index()
                            .threads
                            .get(&thread)
                            .is_some_and(|listed| listed.automation.is_some())
                    }) => {}
            Ok((_, news)) => {
                let shown = match &mut hidden {
                    Some(hidden) => hidden.shown(news),
                    None => Some(news),
                };
                if let Some(news) = shown
                    && !listener.hears(&as_asked(gateway, news, asked)).await
                {
                    return false;
                }
            }
            Err(RecvError::Closed) => return false,
            Err(RecvError::Lagged(_)) => return true,
        }
    }
}
