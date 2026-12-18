pub mod cache;
pub mod changes;
pub mod compose;
pub mod concerns;
pub mod connectors;
pub mod copies;
pub mod crowd;
pub mod devices;
pub mod fence;
pub mod find;
pub mod folders;
pub mod frames;
pub mod holds;
pub mod limits;
pub mod link;
pub mod load;
pub mod models;
pub mod notes;
pub mod pleasantries;
pub mod reach;
pub mod search;
pub mod sending;
pub mod servers;
pub mod sidebar;
pub mod sky;
pub mod subthreads;
pub mod system;
pub mod tabs;
pub mod usage;
pub mod words;

#[cfg(test)]
mod page_types;

use meh_link::api::{Index, News};
use meh_proto::id::{ProjectId, ThreadId};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn apply(index: &mut Index, news: News) {
    match news {
        News::All { index: all } => *index = *all,
        News::State { state, newest } => {
            index.state = *state;
            index.newest = index.newest.max(newest);
        }
        News::Thread { thread, listed } => drop(index.threads.insert(thread, *listed)),
        News::ThreadGone { thread } => drop(index.threads.remove(&thread)),
        News::Worker { worker, info } => {
            if !info.online {
                index.loads.remove(&worker);
            }
            index.workers.insert(worker, *info);
        }
        News::Load { worker, load } => drop(index.loads.insert(worker, load)),
        News::App { app, info } => drop(index.apps.insert(app, info)),
        News::Quota { profile, readings } => drop(index.quotas.insert(profile, readings)),
        News::SignIns { sign_ins } => index.sign_ins = sign_ins,
        News::Pr { pr, card } => match card {
            Some(card) => drop(index.prs.insert(pr, *card)),
            None => drop(index.prs.remove(&pr)),
        },
        News::GitHub { github } => index.github = github,
        News::Handouts { handouts } => index.handouts = Some(handouts),
        News::Alert { .. } | News::Moved { .. } => {}
    }
}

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
