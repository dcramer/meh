pub mod access_revoked;
pub mod actions;
pub mod active_updates;
pub mod activity;
pub mod addresses;
pub mod agent_sign_in;
pub mod agents;
pub mod answers;
pub mod archived;
pub mod artifact_bundle;
pub mod artifact_commands;
pub mod artifact_compose;
pub mod artifact_host;
pub mod artifact_mentions;
pub mod artifact_menu;
pub mod artifact_queries;
pub mod artifact_store;
pub mod attachments;
pub mod automations;
pub mod bandwidth;
pub mod billing_options;
pub mod blocks;
pub mod cards;
mod chunked_download;
pub mod client_state;
pub mod column;
pub mod compose;
pub mod connectors;
pub mod context_usage;
pub mod conversation;
pub mod conversation_status;
pub mod corners;
mod crashes;
pub mod credits;
pub mod day_night;
pub mod device_alerts;
pub mod devices;
pub mod diff;
pub mod disk;
pub mod display_names;
pub mod domain_proxy;
pub mod drafts;
pub mod empty_states;
pub mod extensions;
pub mod file_download;
pub mod files;
pub mod filter_threshold;
pub mod fleet_fixture;
pub mod formatting;
pub mod harness;
pub mod hold_reason;
pub mod html_frames;
pub mod html_page;
pub mod icon_loader;
pub use meh_proto::icons;
pub mod image_cache;
pub mod limits;
pub mod link;
pub mod live_sessions;
pub mod load;
pub mod load_trace;
pub mod local;
pub mod local_host;
pub mod markdown;
pub mod models;
pub mod notifications;
pub mod oauth_callback;
pub mod outbox;
pub mod overview;
pub mod pasted_env;
pub mod pending_changes;
pub mod pending_messages;
pub mod permissions;
pub mod picker;
pub mod presence;
mod private_files;
pub mod project_icon;
pub mod project_page;
pub mod prompts;
pub mod provider_keys;
pub mod pull_request;
pub mod query;
pub mod questions;
pub mod queue;
pub mod reachability;
pub mod reconnect;
pub mod replies;
pub mod search;
mod send_trace;
pub mod session_restore;
pub mod settings;
pub mod sidebar;
pub mod sign_ins;
pub mod sizes;
pub mod skills;
pub mod space_commands;
pub mod space_icon;
pub mod spaces;
pub mod speech;
pub mod stale_prompts;
pub mod subthreads;
pub mod syntax;
pub mod system;
pub mod tabs;
pub mod task_output;
pub mod theme;
pub mod thread_artifacts;
pub mod thread_cache;
pub mod thread_commands;
pub mod thread_menu;
pub mod toasts;
pub mod todos;
pub mod unavailable;
pub mod update_summary;
pub mod usage;
pub mod views;
pub mod webview_inbound;
pub mod webview_outbound;
pub mod workflow;

#[cfg(test)]
mod page_types;

pub use meh_link::servers;

use meh_link::{
    api::{Index, Listed, Threads},
    habitat::HabitatKind,
    legacy_chats,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ProjectId, THREAD_LINK, ThreadId},
    thread::ThreadTarget,
    ui::EXTENSION_PAGE,
};
use std::{
    borrow::Cow,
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
        project_name(index, listed.target),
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

    pub fn shown(self, thread: ThreadId) -> Option<&'a Listed> {
        self.get(thread).filter(|listed| {
            spaces::is_shown(self.index, listed.target) && !automations::is_unpromoted_run(listed)
        })
    }

    pub fn all(self) -> impl Iterator<Item = (ThreadId, &'a Listed)> {
        let besides = self.besides.iter();
        let besides = besides.filter(move |(id, _)| !self.index.threads.contains_key(id));
        let all = self.index.threads.iter().chain(besides);
        all.map(|(id, listed)| (*id, listed))
    }

    pub fn parent(self, thread: ThreadId) -> Option<(ThreadId, String)> {
        let parent = self.get(thread)?.summary.parent?;
        let listed = self.shown(parent)?;
        Some((parent, listed.summary.title.clone()))
    }
}

pub fn parent(index: &Index, thread: ThreadId) -> Option<(ThreadId, String)> {
    Named::new(index, &NONE).parent(thread)
}

pub fn target_elsewhere(index: &Index, thread: ThreadId) -> Option<ThreadTarget> {
    let its = index.threads.get(&thread)?;
    let parent = index.threads.get(&its.summary.parent?)?;
    let target = Some(its.target).filter(|its| its.space().is_none())?;
    (index.state.has_target(target) && target != parent.target).then_some(target)
}

pub fn title_and_where(index: &Index, thread: ThreadId) -> Option<String> {
    let (project, title) = path(index, thread)?;
    let within = parent(index, thread).map_or(project, |(_, title)| title);
    Some(format!("{title} ({within})"))
}

pub fn id_across_versions(target: impl Into<ThreadTarget>) -> Option<ProjectId> {
    legacy_chats::as_project(target.into()).project()
}

pub fn target_icon(target: impl Into<ThreadTarget>) -> &'static str {
    let target = target.into();
    if target.space().is_some() {
        return icons::SPACE;
    }
    match target.is_chat() {
        true => icons::CHAT,
        false => icons::PROJECT,
    }
}

pub fn icon_within(index: &Index, thread: ThreadId) -> &'static str {
    let target = index.threads.get(&thread).map(|listed| listed.target);
    match index.thread_habitat(thread) {
        Some(HabitatKind::Sandbox) => icons::SANDBOX,
        _ => target.map_or(icons::PROJECT, |target| target_icon(target)),
    }
}

pub fn project_name(index: &Index, target: impl Into<ThreadTarget>) -> String {
    let target = target.into();
    if target.space().is_some() {
        return "Space".to_owned();
    }
    let name = index.state.target_name(target);
    name.map_or_else(String::new, Cow::into_owned)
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
