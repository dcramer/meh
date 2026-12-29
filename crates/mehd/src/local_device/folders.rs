use super::LocalDevice;
use crate::log_error;
use meh_link::api::{Report, There, threads::MOST_SCREENS};
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;

pub type Folders = BTreeMap<ThreadId, There>;

fn named(branch: String) -> Option<String> {
    Some(branch).filter(|branch| !branch.is_empty())
}

impl LocalDevice {
    fn is_there<T: PartialEq>(
        &self,
        folders: &mut Folders,
        (thread, now): (ThreadId, T),
        of: impl Fn(&mut There) -> &mut T,
    ) {
        let there = folders.entry(thread).or_default();
        let before = std::mem::replace(of(there), now);
        let is_same = before == *of(there);
        let told = (!is_same).then(|| there.clone());
        if there.is_plain() {
            folders.remove(&thread);
        }
        if let Some(there) = told {
            self.report(Report::There { thread, there });
        }
    }

    pub fn knows_there<T: PartialEq>(
        &self,
        thread: ThreadId,
        now: T,
        of: impl Fn(&mut There) -> &mut T,
    ) {
        let mut held = self.0.held.lock().unwrap();
        self.is_there(&mut held.folders, (thread, now), of);
    }

    pub fn knows_all_there<T: PartialEq + Default>(
        &self,
        mut now: BTreeMap<ThreadId, T>,
        of: impl Fn(&mut There) -> &mut T,
    ) {
        let mut held = self.0.held.lock().unwrap();
        for thread in held.folders.keys() {
            now.entry(*thread).or_default();
        }
        for its in now {
            self.is_there(&mut held.folders, its, &of);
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
        self.forgets_all_but(&all);
        let all = all.into_iter().map(|(id, branch)| (id, named(branch)));
        self.knows_all_there(all.collect(), |there| &mut there.branch);
    }

    fn forgets_all_but<T>(&self, all: &BTreeMap<ThreadId, T>) {
        let mut held = self.0.held.lock().unwrap();
        held.folders.retain(|thread, _| {
            let is_kept = all.contains_key(thread);
            if !is_kept {
                let (thread, there) = (*thread, There::default());
                self.report(Report::There { thread, there });
            }
            is_kept
        });
    }

    pub fn knows_the_branch_of(&self, thread: ThreadId) {
        let its = self.worker().local(thread);
        let Some(its) = log_error("couldn't read which branch a thread has", its) else {
            return;
        };
        let branch = named(its.worktree.branch);
        self.knows_there(thread, branch, |there| &mut there.branch);
    }

    pub fn knows_whats_newest(&self) {
        let all = self
            .worker()
            .look_up(|reads| reads.recent_pages_and_drawings_by_thread());
        let Some(all) = log_error("couldn't read what threads showed last", all) else {
            return;
        };
        self.knows_all_there(all, |there| &mut there.newest);
    }

    pub fn knows_whats_newest_in(&self, thread: ThreadId) {
        let its = self
            .worker()
            .look_up(|reads| reads.recent_pages_and_drawings(thread));
        let Some(newest) = log_error("couldn't read what a thread showed last", its) else {
            return;
        };
        self.knows_there(thread, newest, |there| &mut there.newest);
    }

    pub fn knows_every_screen(&self) {
        let all = self.runtime().all_screens().into_iter();
        let all = all.map(|(thread, its)| (thread, its.into_iter().take(MOST_SCREENS).collect()));
        self.knows_all_there(all.collect(), |there| &mut there.screens);
    }

    pub fn has_no_folder_now(&self, thread: ThreadId) {
        self.0.held.lock().unwrap().folders.remove(&thread);
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::with_a_thread, *};
    use crate::test_worker::{self, StubRuntime};
    use meh_link::api::ScreenRef;
    use meh_proto::{
        content::Block,
        event::{Archived, EventKind},
    };
    use std::sync::Arc;
    use tokio::sync::mpsc::Receiver;

    fn page(url: &str) -> EventKind {
        let block = Block::ResourceLink {
            uri: url.into(),
            name: String::new(),
            mime: None,
            bytes: None,
            resource: None,
        };
        EventKind::Shown {
            content: vec![block],
            by: "show".into(),
            title: None,
        }
    }

    async fn told(reports: &mut Receiver<Report>, is_it: impl Fn(&There) -> bool) {
        loop {
            let report = meh_testing::soon(reports.recv()).await.unwrap();
            if matches!(&report, Report::There { there, .. } if is_it(there)) {
                return;
            }
        }
    }

    #[tokio::test]
    async fn it_says_what_a_thread_shows_and_has_on_screen_also_first_thing_after_a_restart() {
        let folder = meh_testing::TestDir::new();
        let runtime = Arc::new(StubRuntime::default());
        let local_device =
            test_worker::local_device_with_runtime(&folder, runtime.clone(), runtime.clone());
        let thread = with_a_thread(&local_device, &folder).await;
        let (_session, mut reports) = local_device.open(None).await;
        let follows = tokio::spawn(local_device.clone().follow());
        let shows = |url: &str| local_device.worker().record(thread, page(url));
        shows("https://acme.dev").await.unwrap();
        let has_page = |there: &There| there.newest.len() == 1;
        told(&mut reports, has_page).await;
        let open = vec![ScreenRef {
            by: "browser".into(),
            id: "a".into(),
        }];
        runtime.set_open_screens(thread, open.clone());
        told(&mut reports, |there| there.screens == open).await;

        let there = local_device.folder_of(thread);
        let again = test_worker::restart_local_device_with_runtime(&local_device, runtime.clone());
        assert_eq!(again.folder_of(thread), there);
        let many = (0..500).map(|id| ScreenRef {
            by: "browser".into(),
            id: id.to_string(),
        });
        runtime.set_open_screens(thread, many);
        let is_bounded = |there: &There| there.screens.len() == MOST_SCREENS;
        told(&mut reports, is_bounded).await;
        runtime.set_open_screens(thread, vec![]);
        told(&mut reports, |there| there.screens.is_empty()).await;
        local_device
            .worker()
            .archive(thread, Archived::ByHand)
            .await
            .unwrap();
        told(&mut reports, |there| there.newest.is_empty()).await;
        follows.abort();
    }
}
