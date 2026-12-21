use crate::{
    desk::Desk,
    log_error, now_ms,
    store::SavedToolCall,
    tools::{find, find_here, ok_answer, state, work},
    words::say,
    worker::{Update, WorkerError},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::Listed,
};
use meh_proto::{
    event::{Awaited, Checks, EventKind, Wait},
    id::{ThreadId, WaitId},
    thread::Summary,
};
use meh_thread::{Fact, Other, Others, gave_up};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::Duration,
};
use tokio::{
    sync::broadcast::{Receiver, error::RecvError},
    task::AbortHandle,
};

const USUAL_MINUTES: f64 = 60.0;
const MOST_MINUTES: f64 = 24.0 * 60.0;
const LOOK: Duration = Duration::from_secs(3);
const LOOK_AGAIN: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
pub struct WaitFor {
    #[serde(rename = "for")]
    what: What,
    #[serde(default)]
    threads: Vec<ThreadId>,
    minutes: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Threads,
    Checks,
    Review,
    Time,
}

struct Looking {
    waits: BTreeSet<WaitId>,
    rests_since: Option<u64>,
    task: Option<AbortHandle>,
}

fn waits_for_its_pull_request(summary: &Summary) -> impl Iterator<Item = WaitId> {
    let waits = summary.waits.iter();
    let waits = waits.filter(|wait| matches!(wait.what, Awaited::Checks | Awaited::Review));
    waits.map(|wait| wait.id)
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

impl Desk {
    pub async fn begin_wait(
        &self,
        thread: ThreadId,
        wait: WaitFor,
        call_id: Option<&str>,
    ) -> Result<String, Failure> {
        let now = now_ms();
        let minutes = wait.minutes.unwrap_or(USUAL_MINUTES);
        if !minutes.is_finite() || minutes <= 0.0 {
            return Err("minutes has to be more than 0".into());
        }
        let minutes = minutes.min(MOST_MINUTES);
        let id = WaitId::made_at(now);
        let (what, text) = match wait.what {
            What::Threads => {
                let ids = wait.threads;
                if ids.is_empty() {
                    return Err("say which threads to wait for".into());
                }
                if ids.contains(&thread) {
                    return Err("a thread can't wait for itself".into());
                }
                let mut titles = vec![];
                for id in &ids {
                    titles.push(find(self, thread, *id).await?.summary.title);
                }
                (Awaited::Threads { threads: ids }, quoted(&titles))
            }
            What::Checks | What::Review => {
                self.uses_github()?;
                let pr = self.worker().summary(thread).map_err(say)?.pr;
                let number = pr.ok_or("this thread has no pull request")?.number;
                match wait.what {
                    What::Checks => (Awaited::Checks, format!("checks on #{number}")),
                    _ => (Awaited::Review, format!("a review of #{number}")),
                }
            }
            What::Time if minutes < 1.5 => (Awaited::Time, "a minute".to_owned()),
            What::Time => (Awaited::Time, format!("{} minutes", minutes.round())),
        };
        let until_ms = now + (minutes * 60_000.0) as u64;
        let ends = format!(
            "Waiting for {text}. End your turn now: what happens comes as your next message."
        );
        let wait = Wait {
            id,
            what,
            text,
            until_ms,
        };
        let tool_call = call_id.map(|id| SavedToolCall {
            id: id.to_owned(),
            answer: ok_answer(&ends),
        });
        self.worker()
            .wait_tool(thread, wait, tool_call)
            .await
            .map_err(say)?;
        Ok(ends)
    }

    fn awaited(&self, thread: ThreadId, wait: &Wait) -> Option<BTreeMap<ThreadId, Option<Listed>>> {
        let Awaited::Threads { threads } = &wait.what else {
            return None;
        };
        let others = self.0.others.borrow();
        let told = others.get(&thread);
        let told = told.filter(|told| told.waits.contains(&wait.id));
        let is = |id: &ThreadId| match find_here(self, thread, *id) {
            Ok(Some(here)) => Some(Some(here)),
            Ok(None) => told?.are.get(id).cloned(),
            Err(error) => (error.kind == FailureKind::NoThread).then_some(None),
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
        let (mut known, mut far, mut near) = (Others::new(), vec![], vec![]);
        for (id, listed) in awaited {
            let Some(listed) = listed else {
                known.insert(id, Other::Deleted);
                continue;
            };
            let its = &listed.summary;
            let is = format!("{id} \"{}\": {}", its.title, state(&listed.status));
            known.insert(id, Other::there(its, is));
            let has_work = listed.status.is_over();
            if has_work && listed.worker != self.own() {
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
        let fact = Fact::Others { waits, are: known };
        self.worker().know(thread, fact).await
    }

    async fn look_at_its_pull_request(self, thread: ThreadId) {
        while let Ok(before) = self.worker().summary(thread) {
            let waits: Vec<_> = waits_for_its_pull_request(&before).collect();
            let looked = self.pr_at_most(thread, Duration::ZERO).await;
            let looked = log_error("couldn't look at a pull request for a thread", looked);
            let (mut is_told, mut is_current) = (false, false);
            if looked.is_some() || waits.is_empty() {
                let told = self.tell_that_it_looked(thread, waits).await;
                let told = log_error("couldn't tell a thread that meh looked", told);
                (is_told, is_current) = (told.is_some(), told.unwrap_or_default());
            }
            let Ok(after) = self.worker().summary(thread) else {
                return;
            };
            let still_waits = waits_for_its_pull_request(&after).next().is_some();
            let mut waits = after.waits.iter();
            let waits_for_checks = waits.any(|wait| wait.what == Awaited::Checks);
            let has_checks = after.pr.is_none_or(|pr| pr.checks != Checks::None);
            let is_enough = is_current && (has_checks || !waits_for_checks);
            if is_told && (is_enough || !still_waits) {
                return;
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    }

    async fn stop_following_its_pull_request(
        &self,
        thread: ThreadId,
        summary: &Summary,
        looking: &mut HashMap<ThreadId, Looking>,
    ) -> Result<(), WorkerError> {
        if let Some(task) = looking.remove(&thread).and_then(|before| before.task) {
            task.abort();
        }
        match waits_for_its_pull_request(summary).next() {
            Some(_) => self.worker().know(thread, Fact::GitHubIsOff).await,
            None => Ok(()),
        }
    }

    fn follow_its_pull_request(
        &self,
        thread: ThreadId,
        summary: &Summary,
        looking: &mut HashMap<ThreadId, Looking>,
    ) -> Result<(), WorkerError> {
        let waits: BTreeSet<_> = waits_for_its_pull_request(summary).collect();
        let rests_since = gave_up(summary).then_some(summary.seq);
        if waits.is_empty() && rests_since.is_none() {
            looking.remove(&thread);
            return Ok(());
        }
        let before = looking.get(&thread);
        let is_the_same = before.is_some_and(|before| {
            waits.is_subset(&before.waits) && rests_since == before.rests_since
        });
        if is_the_same {
            return Ok(());
        }
        let has_to_look = !waits.is_empty() || self.worker().has_given_up_on_checks(thread)?;
        if let Some(task) = before.and_then(|before| before.task.as_ref()) {
            task.abort();
        }
        let task = has_to_look.then(|| {
            let looks = self.clone().look_at_its_pull_request(thread);
            tokio::spawn(looks).abort_handle()
        });
        looking.insert(
            thread,
            Looking {
                waits,
                rests_since,
                task,
            },
        );
        Ok(())
    }

    async fn bring_facts(
        &self,
        looking: &mut HashMap<ThreadId, Looking>,
    ) -> Result<bool, WorkerError> {
        let open = self.worker().look_up(|reads| reads.open_and_kept())?;
        let open: BTreeMap<_, _> = open.into_iter().map(|(id, its, _)| (id, its)).collect();
        looking.retain(|thread, _| open.contains_key(thread));
        self.0.others.send_if_modified(|told| {
            told.retain(|thread, _| open.get(thread).is_some_and(waits_for_others));
            false
        });
        let mut looks_again = false;
        for (thread, summary) in &open {
            let told = self.tell_of_others(*thread, summary).await;
            looks_again |= log_error("couldn't tell a thread of others", told).is_none();
            let followed = match self.uses_github() {
                Ok(()) => self.follow_its_pull_request(*thread, summary, looking),
                Err(_) => {
                    self.stop_following_its_pull_request(*thread, summary, looking)
                        .await
                }
            };
            looks_again |= log_error("couldn't follow a thread's pull request", followed).is_none();
        }
        Ok(looks_again)
    }

    pub async fn bring_facts_to_threads(self) {
        let mut updates = self.worker().updates();
        let mut github_is_off = self.0.github_is_off.subscribe();
        let mut others = self.0.others.subscribe();
        let mut looking = HashMap::new();
        loop {
            let brought = self.bring_facts(&mut looking).await;
            let looks_again = log_error("couldn't bring facts to threads", brought).unwrap_or(true);
            tokio::select! {
                more = changed(&mut updates) => if !more { return },
                Ok(()) = github_is_off.changed() => {}
                Ok(()) = others.changed() => {}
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
                | EventKind::Archived { .. }
                | EventKind::PrChanged { .. }
                | EventKind::WaitOver { .. }
                | EventKind::SubthreadFinished { .. }
                | EventKind::Background { .. }
                | EventKind::WakeUps { .. }
                | EventKind::Paused { .. }
                | EventKind::SignInNeeded { .. }
                | EventKind::Note { .. }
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
        event::{Event, ModelChoice},
        id::{ProfileId, ProjectId},
    };

    #[tokio::test]
    async fn waits_are_looked_at_again_when_what_a_thread_goes_on_with_changes() {
        let (updates, mut heard) = tokio::sync::broadcast::channel(4);
        let choice = ModelChoice {
            model: "m".into(),
            effort: None,
        };
        let created = EventKind::Created {
            title: "one".into(),
            profile: ProfileId::made_at(1),
            choice,
            parent: None,
        };
        let event = |kind| Event {
            seq: 1,
            at_ms: 1,
            kind,
        };
        let _ = updates.send(Update::Event {
            thread: ThreadId::made_at(1),
            project: ProjectId::made_at(1),
            summary: Box::new(Summary::start(&event(created)).unwrap()),
            event: event(EventKind::WakeUps { wake_ups: vec![] }),
        });
        drop(updates);
        assert!(changed(&mut heard).await);
    }
}
