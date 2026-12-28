#[cfg(test)]
mod tests;

use super::{
    super::{
        LONGEST_LOOK, State, follow,
        graphql::{self, Branch},
        rules::repository_in,
    },
    for_device,
};
use crate::{
    Gateway, Result, View,
    base::work::{Did, Every, Job, Next},
    log_error, now_ms,
};
use meh_link::api::{
    Index, Pushed,
    background_jobs::{JobKey, JobKind},
    gateway_rpc,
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
    asked: BTreeMap<From, Asked>,
    opened: BTreeSet<ThreadId>,
}

type From = (ThreadId, String);
type All = BTreeMap<From, Sought>;

fn key() -> JobKey {
    JobKey::new(JobKind::PullRequests, "branches")
}

fn all_sought(index: &Index) -> All {
    let mut all = All::new();
    let threads = index.threads.iter();
    for (thread, listed) in threads.filter(|(_, it)| it.summary.archived.is_none()) {
        let project = listed.target.project();
        let repository =
            project.and_then(|project| repository_in(&index.state, listed.worker, project));
        let Some(repository) = repository else {
            continue;
        };
        let there = &listed.there;
        let own = there.branch.as_ref().zip(there.pushed.as_ref());
        let also = there.also_pushed.iter().map(|its| (&its.branch, &its.is));
        for (name, pushed) in own.into_iter().chain(also) {
            let branch = Branch {
                repository: repository.clone(),
                name: name.clone(),
            };
            let sought = Sought {
                worker: listed.worker,
                branch,
                pushed: pushed.clone(),
            };
            all.insert((*thread, name.clone()), sought);
        }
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
        self.asked.retain(|from, _| all.contains_key(from));
        self.opened
            .retain(|opened| all.keys().any(|(thread, _)| thread == opened));
    }

    fn due_ms(&self, from: &From, sought: &Sought, now_ms: u64) -> Option<u64> {
        let asked = self.asked.get(from);
        let asked = asked.filter(|asked| asked.about == *sought && asked.at_ms <= now_ms);
        let Some(asked) = asked else {
            return Some(0);
        };
        let opened = self.opened.contains(&from.0).then_some(OPENED_AGAIN);
        let failed = (asked.failures > 0).then(|| wait_after(asked.failures));
        let wait = opened.into_iter().chain(failed).min()?;
        Some(asked.at_ms + wait.as_millis() as u64)
    }

    fn begins(&mut self, all: All, now_ms: u64) -> All {
        let due = all.into_iter().filter(|(from, sought)| {
            let at = self.due_ms(from, sought, now_ms);
            at.is_some_and(|at| at <= now_ms)
        });
        let due: All = due.collect();
        for (from, sought) in &due {
            self.opened.remove(&from.0);
            let before = self.asked.get(from);
            let before = before.filter(|before| before.about == *sought);
            let asked = Asked {
                about: sought.clone(),
                at_ms: now_ms,
                failures: before.map_or(0, |before| before.failures) + 1,
            };
            self.asked.insert(from.clone(), asked);
        }
        due
    }

    fn is_answered(&mut self, from: &From, sought: &Sought) {
        if let Some(asked) = self.asked.get_mut(from)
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
    let is_signed_in = view.github().is_signed_in();
    let finding = &view.mine::<State>().pulls.finding;
    let due = there.iter();
    let next = due.filter_map(|(from, sought)| finding.due_ms(from, sought, now));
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

pub fn note_panel(view: &mut View, thread: ThreadId, panel: &str) {
    if panel == PULL_REQUEST_PANEL {
        let finding = &mut view.mine_mut::<State>().pulls.finding;
        finding.opened.insert(thread);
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
    let found = graphql::find(&github, &branches).await;
    let found = found.inspect_err(|_| gateway.with(|core| follow(&mut core.view())))?;
    for (from, sought) in due {
        let linked = match found.get(&sought.branch) {
            Some(Ok(None)) => Ok(()),
            Some(Ok(Some(id))) => links(&gateway, &from, &sought, id).await,
            Some(Err(trouble)) => Err(trouble.clone().into()),
            None => continue,
        };
        if log_error("couldn't find a thread's pull request", linked).is_some() {
            gateway.with(|core| {
                let mut view = core.view();
                let finding = &mut view.mine_mut::<State>().pulls.finding;
                finding.is_answered(&from, &sought);
            });
        }
    }
    Ok(Next::Never)
}

async fn links(gateway: &Gateway, from: &From, sought: &Sought, id: &PrId) -> Result<()> {
    let known = for_device(gateway, sought.worker, id, Duration::ZERO).await?;
    let is_still = gateway.with(|core| {
        let all = all_sought(core.view().index());
        all.get(from) == Some(sought)
    });
    if !is_still || !known.is.is_open() {
        return Ok(());
    }
    let pr = Box::new(known);
    let what = gateway_rpc::FoundPr { thread: from.0, pr }.into();
    let told = gateway.ask_device(None, sought.worker, None, what, ANSWERS_WITHIN);
    told.await.map(drop)
}
