use crate::shell::Shell;
use gpui_kit::*;
use meh_client::{
    local_host::{self, LocalHost},
    tabs::Key,
};
use meh_proto::pr::{PULL_REQUEST_PANEL, display::Tone};

impl Shell {
    pub(crate) fn local_host(&self, cx: &App) -> Option<LocalHost> {
        LocalHost::of_thread(&self.hub.read(cx).index, self.side.thread?)
    }

    pub(crate) fn tab_title(&self, tab: &meh_client::tabs::Tab, cx: &App) -> String {
        match &tab.key {
            Key::Tool(id) => self
                .side
                .plugin(id)
                .map_or(tab.name.clone(), |plugin| plugin.name.clone()),
            Key::Artifact(id) => self
                .hub
                .read(cx)
                .index
                .artifacts
                .get(id)
                .map_or_else(|| tab.name.clone(), |summary| summary.name.clone()),
            Key::Subthread(thread) => {
                let threads = &self.hub.read(cx).index.threads;
                let listed = threads.get(thread);
                listed.map_or_else(|| tab.name.clone(), |it| it.summary.title.clone())
            }
            Key::Page(_) => {
                local_host::shown_text(self.local_host(cx).as_ref(), &tab.key, &tab.name)
            }
            _ => tab.name.clone(),
        }
    }

    pub(crate) fn tab_icon(&self, tab: &meh_client::tabs::Tab, cx: &App) -> String {
        match &tab.key {
            Key::Artifact(id) => self.hub.read(cx).index.artifacts.get(id).map_or_else(
                || tab.icon.clone(),
                |summary| {
                    crate::ui::known_icon(summary.icon.as_deref().unwrap_or("layout-grid"))
                        .to_owned()
                },
            ),
            _ => tab.icon.clone(),
        }
    }

    pub(crate) fn pull_request_in(&self, key: &Key, cx: &App) -> Option<(&'static str, Tone)> {
        self.pull_request_of(self.side.thread?, key, cx)
    }

    pub(crate) fn pull_request_of(
        &self,
        owner: meh_proto::id::ThreadId,
        key: &Key,
        cx: &App,
    ) -> Option<(&'static str, Tone)> {
        let all = self.pull_requests(owner, cx)?;
        match key {
            Key::Tool(id) if id == PULL_REQUEST_PANEL => Some((all.icon, all.tone)),
            _ => None,
        }
    }
}
