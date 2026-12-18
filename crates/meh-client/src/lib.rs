pub mod browser;
pub mod builds;
pub mod cache;
pub mod carried;
pub mod catching_up;
pub mod changes;
pub mod claim;
pub mod compose;
pub mod connectors;
pub mod copies;
pub mod crowd;
pub mod devices;
pub mod fence;
pub mod find;
pub mod folders;
pub mod frames;
pub mod holds;
pub mod installer;
pub mod licenses;
pub mod limits;
pub mod link;
pub mod load;
pub mod models;
pub mod notes;
pub mod pleasantries;
pub mod prefs;
pub mod reach;
pub mod search;
pub mod sending;
pub mod servers;
pub mod setup;
pub mod sidebar;
pub mod sky;
pub mod speech;
pub mod ssh;
pub mod standing;
pub mod subthreads;
pub mod system;
pub mod tabs;
pub mod updater;
pub mod usage;
pub mod words;
pub mod wsl;

#[cfg(test)]
mod page_types;

#[cfg(all(test, unix))]
mod pretend {
    use std::{
        io::Write as _,
        path::Path,
        process::{Command, Stdio},
    };

    pub fn program(at: &Path, text: &str) {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let never_open_here = "cat > \"$0\" && chmod 755 \"$0\"";
        let mut writing = Command::new("sh")
            .args(["-c", never_open_here])
            .arg(at)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = writing.stdin.take().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        drop(input);
        assert!(writing.wait().unwrap().success());
    }
}

use meh_link::api::{Index, News};
use meh_proto::id::{ProjectId, ThreadId};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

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
