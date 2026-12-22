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
    event::{Awaited, EventKind, Wait},
    id::{ThreadId, WaitId},
    thread::Summary,
};
use meh_thread::{Fact, Other, Others, waits_for_its_pull_request};
use serde::Deserialize;
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::broadcast::{Receiver, error::RecvError};

const USUAL_MINUTES: f64 = 60.0;
const MOST_MINUTES: f64 = 24.0 * 60.0;
const LOOK: Duration = Duration::from_secs(3);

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
            if github_is_off && !waits_for_its_pull_request(summary).is_empty() {
                let told = self.worker().know(*thread, Fact::GitHubIsOff).await;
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
        loop {
            let brought = self.bring_facts().await;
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
            is_sandboxed: false,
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
