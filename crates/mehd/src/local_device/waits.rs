use crate::{
    local_device::{LocalDevice, events::AwaitedEvent},
    log_error, now_ms,
    tools::{find_here, find_raw, in_another, saved_call, state, work},
    worker::{Update, WorkerError},
};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::Listed,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    ci_watch::WatchTarget,
    event::{AutoTrack, Awaited, EventKind, PullRequest, Wait},
    formatting,
    id::{THREAD_LINK, ThreadId, WaitId},
    thread::Summary,
};
use meh_thread::{ExternalUpdate, Other, Others};
use serde::Deserialize;
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::broadcast::{Receiver, error::RecvError};

const USUAL_MINUTES: f64 = 60.0;
const MOST_MINUTES: f64 = 24.0 * 60.0;
const LONGEST_WHY: usize = 120;
const LOOK: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitFor {
    #[serde(default)]
    on: Vec<String>,
    event: Option<AwaitedEvent>,
    why: Option<String>,
    minutes: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On<'a> {
    Thread(&'a str),
    Checks,
    Review,
    Link(&'a str),
}

impl<'a> From<&'a str> for On<'a> {
    fn from(on: &'a str) -> Self {
        match on {
            "checks" => Self::Checks,
            "review" => Self::Review,
            link if link.contains("://") && !link.starts_with(THREAD_LINK) => Self::Link(link),
            name => Self::Thread(name),
        }
    }
}

type For = (Awaited, String);

fn checks_on(pr: &PullRequest) -> For {
    let what = Awaited::Checks { pr: pr.id() };
    (what, format!("checks on #{}", pr.number))
}

fn in_a_line(why: &str) -> Option<String> {
    let words: Vec<_> = why.split_whitespace().collect();
    let line: String = words.join(" ").chars().take(LONGEST_WHY).collect();
    let line = line.trim_end_matches('.');
    (!line.is_empty()).then(|| line.to_owned())
}

fn named(of: &WatchTarget) -> String {
    match of {
        WatchTarget::Commit { .. } | WatchTarget::PullRequest { .. } => format!("checks on {of}"),
        WatchTarget::Run { .. } => format!("{of} on GitHub"),
    }
}

pub fn automatic_wait(thread: ThreadId, title: &str) -> Wait {
    automatic_wait_after(thread, title, None)
}

pub fn automatic_wait_after(thread: ThreadId, title: &str, after_seq: Option<u64>) -> Wait {
    let now = now_ms();
    let mut auto_track = AutoTrack::default();
    if let Some(seq) = after_seq {
        auto_track.after_seq.insert(thread, seq);
    }
    Wait {
        id: WaitId::made_at(now),
        what: Awaited::Threads {
            threads: vec![thread],
        },
        text: format!("\"{title}\""),
        until_ms: now + (MOST_MINUTES * 60_000.0) as u64,
        has_deadline: false,
        is_automatic: true,
        auto_track,
    }
}

fn waits_for_others(summary: &Summary) -> bool {
    let mut waits = summary.waits.iter();
    waits.any(|wait| matches!(wait.what, Awaited::Threads { .. }))
}

fn quoted(titles: &[String]) -> String {
    match titles {
        [] => "nothing".to_owned(),
        [one] => format!("\"{one}\""),
        [one, two] => format!("\"{one}\" and \"{two}\""),
        [one, rest @ ..] => format!("\"{one}\" and {} other threads", rest.len()),
    }
}

impl LocalDevice {
    pub async fn begin_wait(
        &self,
        thread: ThreadId,
        wait: WaitFor,
        call_id: Option<&str>,
    ) -> Result<String, RpcError> {
        let now = now_ms();
        let minutes = wait.minutes.unwrap_or(USUAL_MINUTES);
        if !minutes.is_finite() || minutes <= 0.0 {
            return Err("deadline must be greater than 0".into());
        }
        let deadline_clamped = minutes > MOST_MINUTES;
        let minutes = minutes.min(MOST_MINUTES);
        let until_ms = now + (minutes * 60_000.0) as u64;
        let (mut threads, mut all) = (vec![], Vec::<For>::new());
        for on in &wait.on {
            all.push(match On::from(on.as_str()) {
                On::Thread(id) => {
                    let id = id.parse();
                    threads.push(id.map_err(|_| format!("no thread is called {on}"))?);
                    continue;
                }
                On::Checks => self.on_checks(thread).await?,
                On::Review => self.on_a_review(thread).await?,
                On::Link(link) => self.on_a_link(thread, link)?,
            });
        }
        if !threads.is_empty() {
            all.push(self.on_threads(thread, threads).await?);
        }
        let why = wait.why.as_deref().and_then(in_a_line);
        match (&mut all[..], why) {
            ([], _) if wait.event.is_some() => {}
            ([], None) if wait.minutes.is_none() => {
                let why = "say what to wait for in on or event, or how long with deadline";
                return Err(why.into());
            }
            ([], why) => {
                let lasts = || formatting::minutes(until_ms - now);
                all.push((Awaited::Time, why.unwrap_or_else(lasts)));
            }
            ([(Awaited::Build { .. }, text)], Some(why)) => *text = why,
            _ => {}
        }
        let mut all: Vec<_> = all
            .into_iter()
            .map(|its| (WaitId::made_at(now), its))
            .collect();
        if let Some(event) = wait.event {
            let id = WaitId::made_at(now);
            let event = self.subscribe_to_event(thread, id, until_ms, event);
            all.push((id, event.await?));
        }
        let texts: Vec<_> = all.iter().map(|(_, (_, text))| text.clone()).collect();
        let mut reply = serde_json::json!({
            "waiting_for": texts,
            "deadline_minutes": minutes,
            "next": "end_turn",
        });
        if deadline_clamped {
            reply["deadline_clamped"] = serde_json::json!(true);
        }
        let ends = reply.to_string();
        let has_deadline = wait.minutes.is_some();
        let waits = all.into_iter().map(|(id, (what, text))| Wait {
            id,
            what,
            text,
            until_ms,
            has_deadline,
            is_automatic: false,
            auto_track: Default::default(),
        });
        let waits = waits.collect();
        let tool_call = saved_call(call_id, &ends);
        self.worker()
            .wait_tool(thread, waits, tool_call)
            .await
            .map_err(error_string)?;
        Ok(ends)
    }

    async fn on_threads(&self, thread: ThreadId, ids: Vec<ThreadId>) -> Result<For, RpcError> {
        if ids.contains(&thread) {
            return Err("a thread can't wait for itself".into());
        }
        let target = self.worker().target(thread).map_err(error_string)?;
        let mut titles = vec![];
        for id in &ids {
            titles.push(find_raw(self, thread, target, *id).await?.summary.title);
        }
        Ok((Awaited::Threads { threads: ids }, quoted(&titles)))
    }

    async fn on_a_review(&self, thread: ThreadId) -> Result<For, RpcError> {
        self.uses_github()?;
        let pr = self.pr_at_hand(thread).await?;
        let pr = pr.ok_or("this thread has no pull request")?;
        let what = Awaited::Review { pr: pr.id() };
        Ok((what, format!("a review of #{}", pr.number)))
    }

    async fn on_checks(&self, thread: ThreadId) -> Result<For, RpcError> {
        self.uses_github()?;
        let pr = self.pr_at_hand(thread).await?;
        if let Some(pr) = pr.as_ref().filter(|pr| pr.is_open())
            && !self.works_beside(thread).await
        {
            return Ok(checks_on(pr));
        }
        let local_device = self.clone();
        let push = meh_telemetry::blocking(move || local_device.last_push(thread)).await;
        let push = push.map_err(error_string)?.map_err(error_string)?;
        match (push, pr) {
            (Some(of), _) => self.on_a_build(thread, of),
            (None, Some(pr)) => Ok(checks_on(&pr)),
            (None, None) => {
                Err("this thread has no pull request, and hasn't pushed a commit".into())
            }
        }
    }

    async fn works_beside(&self, thread: ThreadId) -> bool {
        let branch = self.checked_out_branch(thread).await;
        branch.is_some_and(|branch| self.open_pr_from(thread, &branch).is_none())
    }

    fn on_a_link(&self, thread: ThreadId, link: &str) -> Result<For, RpcError> {
        self.uses_github()?;
        let summary = self.worker().summary(thread).map_err(error_string)?;
        let of = WatchTarget::of_url(link).ok_or_else(|| {
            format!("{link} isn't a link to a run, a whole commit or a pull request on GitHub")
        })?;
        let is_its = |pr: &&PullRequest| WatchTarget::of_url(&pr.url).as_ref() == Some(&of);
        if let Some(own) = summary.pull_requests().find(is_its) {
            return Ok(checks_on(own));
        }
        self.on_a_build(thread, of)
    }

    fn on_a_build(&self, thread: ThreadId, of: WatchTarget) -> Result<For, RpcError> {
        let (its, asked) = (self.repository_of(thread), of.repository());
        let all = self.state().repositories_for(self.own());
        let mut watched = its.iter().chain(&all);
        if !watched.any(|one| one.eq_ignore_ascii_case(asked)) {
            let its = its.ok_or("this project isn't on GitHub")?;
            return Err(format!(
                "meh only watches {its} for this project, and not {asked}. Wait for some time \
                 instead, and look yourself"
            )
            .into());
        }
        let text = named(&of);
        Ok((Awaited::Build { of }, text))
    }

    fn awaited(&self, thread: ThreadId, wait: &Wait) -> Option<BTreeMap<ThreadId, Option<Listed>>> {
        let Awaited::Threads { threads } = &wait.what else {
            return None;
        };
        let others = self.0.others.borrow();
        let told = others.get(&thread);
        let told = told.filter(|told| told.waits.contains(&wait.id));
        let is = |id: &ThreadId| match find_here(self, thread, *id) {
            Ok(Some(here)) => {
                let is_told_soon = self.worker().has_news_on_its_way(thread, *id);
                (!is_told_soon.unwrap_or(false)).then_some(Some(here))
            }
            Ok(None) => told?.are.get(id).cloned(),
            Err(error) => (error.kind == RpcErrorKind::NoThread).then_some(None),
        };
        threads.iter().map(|id| Some((*id, is(id)?))).collect()
    }

    async fn tell_of_others(&self, thread: ThreadId, summary: &Summary) -> Result<(), WorkerError> {
        let (mut waits, mut awaited) = (vec![], BTreeMap::new());
        for wait in &summary.waits {
            if let Some(its) = self.awaited(thread, wait) {
                waits.push(wait.id);
                awaited.extend(its);
            }
        }
        if waits.is_empty() {
            return Ok(());
        }
        let target = self.worker().target(thread)?;
        let (mut known, mut far, mut near) = (Others::new(), vec![], vec![]);
        for (id, listed) in awaited {
            let Some(listed) = listed else {
                known.insert(id, Other::Deleted);
                continue;
            };
            let its = &listed.summary;
            let asks = match its.question {
                Some(_) => ". Its whole question is in thread_read",
                None => "",
            };
            let mut is = format!("{id} \"{}\": {}{asks}", its.title, state(&listed));
            let has_work = listed.status.is_over();
            let is_near = listed.worker == self.own();
            if has_work && is_near && listed.target != target {
                is = format!("{is}. {}", in_another(self, &listed));
            }
            let only_the_person = is_near
                .then(|| self.worker().asks(id).ok().flatten())
                .flatten()
                .map(|asks| asks.only_the_person);
            known.insert(id, Other::there_with(its, only_the_person, is));
            if has_work && !is_near {
                far.push((id, listed));
            } else if has_work {
                near.push(id);
            }
        }
        if !self.worker().would_end_a_wait(thread, &known)? {
            return Ok(());
        }
        for id in near {
            let brought = self.worker().brings_commits(id, thread).await;
            log_error("couldn't bring a thread's commits to another", brought);
        }
        for (id, listed) in far {
            if let Some(Other::There { is, .. }) = known.get_mut(&id) {
                *is = format!("{is}. {}", work(self, thread, id, &listed).await);
            }
        }
        let fact = ExternalUpdate::Others { waits, are: known };
        self.worker().know(thread, fact).await
    }

    async fn start_no_fixes(&self) -> Result<(), WorkerError> {
        for thread in self.worker().look_up(|reads| reads.about_to_fix())? {
            self.worker()
                .know(thread, ExternalUpdate::AutoFixIsOff)
                .await?;
        }
        Ok(())
    }

    async fn bring_facts(&self) -> Result<bool, WorkerError> {
        let told: Vec<_> = self.0.others.borrow().keys().copied().collect();
        let open = self.worker().look_up(|reads| reads.open_threads())?;
        let open: BTreeMap<_, _> = open.into_iter().map(|its| (its.id, its.summary)).collect();
        let github_is_off = self.uses_github().is_err();
        self.0.others.send_if_modified(|others| {
            for thread in told {
                if !open.get(&thread).is_some_and(waits_for_others) {
                    others.remove(&thread);
                }
            }
            false
        });
        let mut looks_again = false;
        for (thread, summary) in &open {
            let told = self.tell_of_others(*thread, summary).await;
            looks_again |= log_error("couldn't tell a thread of others", told).is_none();
            let is_on_github = summary.waits.iter().any(|wait| wait.what.is_on_github());
            if github_is_off && is_on_github {
                let told = self
                    .worker()
                    .know(*thread, ExternalUpdate::GitHubIsOff)
                    .await;
                looks_again |=
                    log_error("couldn't tell a thread that GitHub is off", told).is_none();
            }
        }
        Ok(looks_again)
    }

    pub async fn bring_facts_to_threads(self) {
        let mut updates = self.worker().updates();
        let mut github_is_off = self.0.github_is_off.subscribe();
        let mut others = self.0.others.subscribe();
        let mut fixes_itself = self.0.fixes_itself.subscribe();
        let mut may_fix = true;
        loop {
            let brought = self.bring_facts().await;
            let mut looks_again =
                log_error("couldn't bring facts to threads", brought).unwrap_or(true);
            if may_fix && *self.0.fixes_itself.borrow() == Some(false) {
                let told = self.start_no_fixes().await;
                may_fix = log_error("couldn't tell threads that auto-fix is off", told).is_none();
                looks_again |= may_fix;
            }
            tokio::select! {
                more = changed(&mut updates) => if !more { return },
                Ok(()) = github_is_off.changed() => {}
                Ok(()) = others.changed() => {}
                Ok(()) = fixes_itself.changed() => may_fix = true,
                () = tokio::time::sleep(LOOK), if looks_again => {}
            }
        }
    }
}

async fn changed(updates: &mut Receiver<Update>) -> bool {
    loop {
        match updates.recv().await {
            Ok(Update::Event { event, .. }) => match event.kind {
                EventKind::TurnFinished { .. }
                | EventKind::Asked { .. }
                | EventKind::SecretAsked(_)
                | EventKind::Archived { .. }
                | EventKind::PrChanged { .. }
                | EventKind::WaitOver { .. }
                | EventKind::SubthreadFinished { .. }
                | EventKind::Background { .. }
                | EventKind::WakeUps { .. }
                | EventKind::Paused { .. }
                | EventKind::SignInNeeded { .. }
                | EventKind::Note { .. }
                | EventKind::GoalStuck { .. }
                | EventKind::GoalOver { .. }
                | EventKind::ParentChanged { .. }
                | EventKind::Restored
                | EventKind::Waiting(_) => return true,
                _ => {}
            },
            Ok(Update::Summary { .. } | Update::Gone { .. }) | Err(RecvError::Lagged(_)) => {
                return true;
            }
            Ok(_) => {}
            Err(RecvError::Closed) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::Event,
        id::{ProfileId, ProjectId},
    };

    #[test]
    fn each_kind_of_target_is_told_apart() {
        let run = "https://github.com/acme/api/actions/runs/7";
        let odd = "http://localhost/checks";
        assert_eq!(On::from("checks"), On::Checks);
        assert_eq!(On::from("review"), On::Review);
        assert_eq!(On::from(run), On::Link(run));
        assert_eq!(On::from(odd), On::Link(odd));
        for name in [
            "Verify the Mac apps",
            "checks of the app",
            "47049b4",
            "meh://thread/47049B4",
            "",
        ] {
            assert_eq!(On::from(name), On::Thread(name));
        }
    }

    #[tokio::test]
    async fn waits_are_looked_at_again_when_what_a_thread_goes_on_with_changes() {
        let (updates, mut heard) = tokio::sync::broadcast::channel(4);
        let _ = updates.send(Update::Event {
            thread: ThreadId::made_at(1),
            target: ProjectId::made_at(1).into(),
            summary: Box::new(meh_testing::thread_summary("one", ProfileId::made_at(1), 1)),
            event: Event {
                seq: 1,
                at_ms: 1,
                kind: EventKind::WakeUps { wake_ups: vec![] },
            },
        });
        drop(updates);
        assert!(changed(&mut heard).await);
    }
}
