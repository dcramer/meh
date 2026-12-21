use super::Desk;
use crate::log_error;
use meh_link::api::{Report, There};
use meh_proto::id::ThreadId;
use std::collections::{BTreeMap, BTreeSet};

pub type Folders = BTreeMap<ThreadId, There>;

fn named(branch: String) -> Option<String> {
    Some(branch).filter(|branch| !branch.is_empty())
}

pub fn are_only<T: Default>(
    all: &mut Folders,
    mut now: BTreeMap<ThreadId, T>,
    of: impl Fn(&mut There) -> &mut T,
) {
    for (thread, there) in &mut *all {
        *of(there) = now.remove(thread).unwrap_or_default();
    }
    for (thread, its) in now {
        *of(all.entry(thread).or_default()) = its;
    }
}

impl Desk {
    pub fn set_folders(&self, change: impl FnOnce(&mut Folders)) {
        let mut held = self.0.held.lock().unwrap();
        let before = held.folders.clone();
        change(&mut held.folders);
        held.folders.retain(|_, there| !there.is_plain());
        let all: BTreeSet<_> = before.keys().chain(held.folders.keys()).copied().collect();
        for thread in all {
            let there = held.folders.get(&thread);
            if before.get(&thread) != there {
                let there = there.cloned().unwrap_or_default();
                self.report(Report::There { thread, there });
            }
        }
    }

    pub fn folders_that(&self, does: impl Fn(&There) -> bool) -> Vec<ThreadId> {
        let held = self.0.held.lock().unwrap();
        let its = held.folders.iter().filter(|(_, there)| does(there));
        its.map(|(thread, _)| *thread).collect()
    }

    pub fn folder_of(&self, thread: ThreadId) -> There {
        let held = self.0.held.lock().unwrap();
        held.folders.get(&thread).cloned().unwrap_or_default()
    }

    pub fn knows_every_branch(&self) {
        let all = self.worker().look_up(|reads| reads.branches());
        let Some(all) = log_error("couldn't read which branches threads have", all) else {
            return;
        };
        self.set_folders(|folders| {
            folders.retain(|thread, _| all.contains_key(thread));
            let all = all.into_iter().map(|(id, branch)| (id, named(branch)));
            are_only(folders, all.collect(), |there| &mut there.branch);
        });
    }

    pub fn knows_the_branch_of(&self, thread: ThreadId) {
        let its = self.worker().local(thread);
        let Some(its) = log_error("couldn't read which branch a thread has", its) else {
            return;
        };
        self.set_folders(|folders| {
            folders.entry(thread).or_default().branch = named(its.worktree.branch);
        });
    }

    pub fn has_no_folder_now(&self, thread: ThreadId) {
        self.0.held.lock().unwrap().folders.remove(&thread);
    }

    pub fn has_nothing_unsaved(&self, thread: ThreadId) {
        self.set_folders(|folders| {
            if let Some(its) = folders.get_mut(&thread) {
                its.unsaved = None;
            }
        });
    }
}
