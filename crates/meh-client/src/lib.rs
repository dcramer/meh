pub mod absent;
pub mod activity;
pub mod acts;
pub mod addresses;
pub mod agent_sign_in;
pub mod agents;
pub mod answers;
pub mod archived;
mod asking;
pub mod asks;
pub mod attached;
pub mod blocks;
pub mod board;
pub mod cards;
pub mod changes;
pub mod column;
mod coming;
pub mod compose;
pub mod connectors;
pub mod conversation;
pub mod copies;
pub mod corners;
mod crashes;
pub mod credits;
pub mod crowd;
pub mod devices;
pub mod diff;
pub mod disk;
pub mod door;
pub mod drafts;
pub mod drawings;
pub mod extensions;
pub mod fence;
pub mod files;
pub mod find;
pub mod found;
pub mod frames;
pub mod harness;
pub mod here;
pub mod holds;
pub mod html_page;
pub mod limits;
pub mod link;
pub mod live;
pub mod load;
pub mod local;
pub mod look;
pub mod mock;
pub mod models;
pub mod names;
pub mod notes;
pub mod notifications;
pub mod on_page;
pub mod opening;
pub mod outbox;
pub mod overview;
pub mod paying;
pub mod permissions;
pub mod picker;
pub mod pleasantries;
pub mod printed;
pub mod project_icon;
pub mod project_page;
pub mod prompts;
pub mod provider_keys;
pub mod pull_request;
pub mod query;
pub mod questions;
pub mod queue;
pub mod reach;
pub mod reconnect;
pub mod returning;
pub mod said;
pub mod saving;
pub mod search;
pub mod sending;
pub mod settings;
pub mod shut_out;
pub mod sidebar;
pub mod sign_ins;
pub mod skills;
pub mod sky;
pub mod speech;
pub mod subthreads;
pub mod syntax;
pub mod system;
pub mod tabs;
pub mod tells;
pub mod things;
pub mod to_thread;
pub mod toasts;
pub mod todos;
pub mod underway;
pub mod usage;
pub mod views;
pub mod words;
pub mod workflow;

#[cfg(test)]
mod page_types;

pub use meh_link::servers;

use meh_link::{
    api::{Index, Listed, Threads},
    habitat::HabitatKind,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ProjectId, THREAD_LINK, ThreadId},
    ui::EXTENSION_PAGE,
};
use std::{
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn path(index: &Index, thread: ThreadId) -> Option<(String, String)> {
    let listed = index.threads.get(&thread)?;
    Some((
        project_name(index, listed.project),
        listed.summary.title.clone(),
    ))
}

static NONE: Threads = Threads::new();

#[derive(Clone, Copy)]
pub struct Named<'a> {
    index: &'a Index,
    besides: &'a Threads,
}

impl<'a> Named<'a> {
    pub fn new(index: &'a Index, besides: &'a Threads) -> Self {
        Self { index, besides }
    }

    pub fn get(self, thread: ThreadId) -> Option<&'a Listed> {
        let listed = self.index.threads.get(&thread);
        listed.or_else(|| self.besides.get(&thread))
    }

    pub fn all(self) -> impl Iterator<Item = (ThreadId, &'a Listed)> {
        let besides = self.besides.iter();
        let besides = besides.filter(move |(id, _)| !self.index.threads.contains_key(id));
        let all = self.index.threads.iter().chain(besides);
        all.map(|(id, listed)| (*id, listed))
    }

    pub fn parent(self, thread: ThreadId) -> Option<(ThreadId, String)> {
        let parent = self.get(thread)?.summary.parent?;
        let title = self.get(parent)?.summary.title.clone();
        Some((parent, title))
    }
}

pub fn parent(index: &Index, thread: ThreadId) -> Option<(ThreadId, String)> {
    Named::new(index, &NONE).parent(thread)
}

pub fn project_elsewhere(index: &Index, thread: ThreadId) -> Option<ProjectId> {
    let its = index.threads.get(&thread)?;
    let parent = index.threads.get(&its.summary.parent?)?;
    let is_known = index.state.projects.contains_key(&its.project);
    (is_known && its.project != parent.project).then_some(its.project)
}

pub fn title_and_where(index: &Index, thread: ThreadId) -> Option<String> {
    let (project, title) = path(index, thread)?;
    let within = parent(index, thread).map_or(project, |(_, title)| title);
    Some(format!("{title} ({within})"))
}

pub fn project_icon(index: &Index, project: ProjectId) -> &'static str {
    match index.state.is_for_chats(project) {
        true => "message-circle",
        false => "folder",
    }
}

pub fn icon_within(index: &Index, thread: ThreadId) -> &'static str {
    let project = index.threads.get(&thread).map(|listed| listed.project);
    match index.lives_in(thread) {
        Some(HabitatKind::Sandbox) => "box",
        _ => project.map_or("folder", |project| project_icon(index, project)),
    }
}

pub fn project_name(index: &Index, project: ProjectId) -> String {
    index
        .state
        .projects
        .get(&project)
        .map_or_else(String::new, |p| p.name.clone())
}

pub fn link_to(thread: ThreadId) -> String {
    format!("{THREAD_LINK}{thread}")
}

pub fn read_link(link: &str) -> Option<ThreadId> {
    read_after(THREAD_LINK, link)
}

pub fn read_extension_page(link: &str) -> Option<ExtensionId> {
    read_after(EXTENSION_PAGE, link)
}

fn read_after<T: FromStr>(start: &str, link: &str) -> Option<T> {
    let its = link.trim().strip_prefix(start)?;
    its.trim_end_matches('/').parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_opens_the_thread_or_the_extensions_page_it_names() {
        let thread = ThreadId::made_at(1);
        assert_eq!(read_link(&link_to(thread)), Some(thread));
        let page = read_extension_page("meh://extension/github");
        assert_eq!(page.unwrap().as_str(), "github");
        assert_eq!(read_link("meh://extension/github"), None);
        assert_eq!(read_extension_page("https://github.com"), None);
    }
}
