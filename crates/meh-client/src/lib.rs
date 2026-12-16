//! Everything an app knows and does, apart from drawing it: the connection to a
//! gateway, what the sidebar shows, and how things are put into words. The desktop
//! app draws this with GPUI. None of it needs a window, so all of it can be tested.

pub mod chatgpt;
pub mod compose;
pub mod frames;
pub mod link;
pub mod notes;
pub mod pleasantries;
pub mod prefs;
pub mod setup;
pub mod sidebar;
pub mod usage;
pub mod words;
pub mod wsl;

use meh_link::api::{Index, News};
use meh_proto::id::{ProjectId, ThreadId};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Windows opens a terminal window for each program an app runs, unless it's told not to.
pub fn without_window(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Bring what the app knows up to date.
pub fn apply(index: &mut Index, news: News) {
    match news {
        News::All { index: all } => *index = *all,
        News::State { state, newest } => {
            index.state = *state;
            index.newest = index.newest.max(newest);
        }
        News::Thread { thread, listed } => drop(index.threads.insert(thread, *listed)),
        News::ThreadGone { thread } => drop(index.threads.remove(&thread)),
        News::Worker { worker, info } => drop(index.workers.insert(worker, *info)),
        News::Quota { profile, readings } => drop(index.quotas.insert(profile, readings)),
        News::SignIns { sign_ins } => index.sign_ins = sign_ins,
        // Neither is about the index: whoever listens acts on them.
        News::Alert { .. } | News::Moved { .. } => {}
    }
}

/// A thread's name in the top bar: its project, then its title.
pub fn path(index: &Index, thread: ThreadId) -> Option<(String, String)> {
    let listed = index.threads.get(&thread)?;
    Some((
        project_name(index, listed.project),
        listed.summary.title.clone(),
    ))
}

pub fn project_name(index: &Index, project: ProjectId) -> String {
    index
        .state
        .projects
        .get(&project)
        .map_or_else(String::new, |p| p.name.clone())
}

/// Links that open a thread, for "Copy link".
pub fn link_to(thread: ThreadId) -> String {
    format!("meh://thread/{thread}")
}

pub fn read_link(link: &str) -> Option<ThreadId> {
    link.trim()
        .strip_prefix("meh://thread/")?
        .trim_end_matches('/')
        .parse()
        .ok()
}
