#[cfg(test)]
mod tests;

use super::{
    super::{
        LONGEST_LOOK, State,
        asking::{self, Branch},
        follow,
        rules::repository_in,
    },
    for_device, is_open,
};
use crate::{
    gateway::{
        Gateway, Result, View,
        base::work::{Did, Every, Job, Next},
    },
    log_error, now_ms,
};
use meh_link::api::{
    Index, Pushed, order,
    threads::UsePanel,
    work::{Key, Kind},
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    pr::{PULL_REQUEST_PANEL, PrId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const OPENED_AGAIN: Duration = Duration::from_secs(30);
const AFTER_A_FAILURE: Duration = Duration::from_secs(60);
const AT_MOST_AFTER_FAILURES: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, PartialEq)]
struct Sought {
    worker: DeviceId,
    branch: Branch,
    pushed: Pushed,
}

#[derive(Clone, Debug, PartialEq)]
struct Asked {
    about: Sought,
    at_ms: u64,
    failures: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    who: Option<String>,
    asked: BTreeMap<ThreadId, Asked>,
    opened: BTreeSet<ThreadId>,
}

type All = BTreeMap<ThreadId, Sought>;

fn key() -> Key {
    Key::new(Kind::PullRequests, "branches")
}

fn all_sought(index: &Index) -> All {
    let mut all = All::new();
    for (worker, info) in &index.workers {
        let its = info.threads.pushed.iter().filter_map(|(thread, pushed)| {
            let listed = index.threads.get(thread)?;
            let summary = &listed.summary;
            if listed.worker != *worker || summary.archived.is_some() || is_open(summary) {
                return None;
            }
            let branch = Branch {
                repository: repository_in(&index.state, *worker, listed.project)?,
                name: info.threads.branches.get(thread)?.clone(),
            };
            let sought = Sought {
                worker: *worker,
                branch,
                pushed: pushed.clone(),
            };
            Some((*thread, sought))
        });
        all.extend(its);
    }
    all
}

fn wait_after(failures: u32) -> Duration {
    let wait = AFTER_A_FAILURE.saturating_mul(2_u32.saturating_pow(failures.saturating_sub(1)));
    wait.min(AT_MOST_AFTER_FAILURES)
}

impl Finding {
    fn keeps_only(&mut self, all: &All, who: Option<&String>) {
        if self.who.as_ref() != who {
            self.who = who.cloned();
            self.asked.clear();
        }
        self.asked.retain(|thread, _| all.contains_key(thread));
        self.opened.retain(|thread| all.contains_key(thread));
    }

    fn due_ms(&self, thread: ThreadId, sought: &Sought, now_ms: u64) -> Option<u64> {
        let asked = self.asked.get(&thread);
        let asked = asked.filter(|asked| asked.about == *sought && asked.at_ms <= now_ms);
        let Some(asked) = asked else {
            return Some(0);
        };
        let opened = self.opened.contains(&thread).then_some(OPENED_AGAIN);
        let failed = (asked.failures > 0).then(|| wait_after(asked.failures));
        let wait = opened.into_iter().chain(failed).min()?;
        Some(asked.at_ms + wait.as_millis() as u64)
    }

    fn begins(&mut self, all: All, now_ms: u64) -> All {
        let due = all.into_iter().filter(|(thread, sought)| {
            let at = self.due_ms(*thread, sought, now_ms);
            at.is_some_and(|at| at <= now_ms)
        });
        let due: All = due.collect();
        for (thread, sought) in &due {
            self.opened.remove(thread);
            let before = self.asked.get(thread);
            let before = before.filter(|before| before.about == *sought);
            let asked = Asked {
                about: sought.clone(),
                at_ms: now_ms,
                failures: before.map_or(0, |before| before.failures) + 1,
            };
            self.asked.insert(*thread, asked);
        }
        due
    }

    fn is_answered(&mut self, thread: ThreadId, sought: &Sought) {
        if let Some(asked) = self.asked.get_mut(&thread)
            && asked.about == *sought
        {
            asked.failures = 0;
        }
    }
}

fn those_there(view: &mut View) -> All {
    let mut all = all_sought(view.index());
    let who = view.index().github.who.clone();
    let finding = &mut view.mine_mut::<State>().pulls.finding;
    finding.keeps_only(&all, who.as_ref());
    let workers = &view.index().workers;
    all.retain(|_, sought| workers.get(&sought.worker).is_some_and(|it| it.online));
    all
}

pub fn plan(view: &mut View) {
    if view.work(|work| work.joins(&key())).is_some() {
        return;
    }
    let now = now_ms();
    let there = those_there(view);
    let is_signed_in = view.github().token().is_some();
    let finding = &view.mine::<State>().pulls.finding;
    let due = there.iter();
    let next = due.filter_map(|(thread, sought)| finding.due_ms(*thread, sought, now));
    let next = next.min().filter(|_| is_signed_in);
    view.work(|work| match next {
        Some(at) => {
            let job = Job {
                key: key(),
                every: Every::ONLY_WHEN_ASKED,
                last_ms: None,
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, finds_those_due);
            work.at(&key(), at, now);
        }
        None => work.stop(&key()),
    });
}

pub fn note_panel(view: &mut View, its: &UsePanel) {
    if its.panel == PULL_REQUEST_PANEL {
        let finding = &mut view.mine_mut::<State>().pulls.finding;
        finding.opened.insert(its.thread);
        plan(view);
    }
}

async fn finds_those_due(gateway: Gateway, _: String) -> Did {
    let (github, due) = gateway.with(|core| {
        let mut view = core.view();
        let github = view.github().clone();
        let there = those_there(&mut view);
        let finding = &mut view.mine_mut::<State>().pulls.finding;
        (github, finding.begins(there, now_ms()))
    });
    let branches: BTreeSet<_> = due.values().map(|its| its.branch.clone()).collect();
    let branches: Vec<_> = branches.into_iter().collect();
    let found = asking::find(&github, &branches).await;
    let found = found.inspect_err(|_| gateway.with(|core| follow(&mut core.view())))?;
    for (thread, sought) in due {
        let linked = match found.get(&sought.branch) {
            Some(Ok(None)) => Ok(()),
            Some(Ok(Some(id))) => links(&gateway, thread, &sought, id).await,
            Some(Err(trouble)) => Err(trouble.clone().into()),
            None => continue,
        };
        if log_error("couldn't find a thread's pull request", linked).is_some() {
            gateway.with(|core| {
                let mut view = core.view();
                let finding = &mut view.mine_mut::<State>().pulls.finding;
                finding.is_answered(thread, &sought);
            });
        }
    }
    Ok(Next::Never)
}

async fn links(gateway: &Gateway, thread: ThreadId, sought: &Sought, id: &PrId) -> Result<()> {
    let known = for_device(gateway, sought.worker, id, Duration::ZERO).await?;
    let is_still = gateway.with(|core| {
        let all = all_sought(core.view().index());
        all.get(&thread) == Some(sought)
    });
    if !is_still || !known.is.is_open() {
        return Ok(());
    }
    let pr = Box::new(known);
    let what = order::FoundPr { thread, pr }.into();
    let told = gateway.ask_device(None, sought.worker, None, what, ANSWERS_WITHIN);
    told.await.map(drop)
}
