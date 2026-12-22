use crate::{
    desk::Desk,
    log_error, now_ms, repository,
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
    event::{Awaited, EventKind, PrState, PullRequest, Wait},
    id::{ThreadId, WaitId},
    pr::PrId,
    remote::github_repository,
    thread::Summary,
    watched::Watched,
    words,
};
use meh_thread::{Fact, Other, Others};
use serde::Deserialize;
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::broadcast::{Receiver, error::RecvError};

const USUAL_MINUTES: f64 = 60.0;
const MOST_MINUTES: f64 = 24.0 * 60.0;
const LONGEST_WHY: usize = 120;
const LOOK: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
pub struct WaitFor {
    #[serde(default)]
    on: Vec<String>,
    why: Option<String>,
    minutes: Option<f64>,
}

type For = (Awaited, String);

fn in_a_line(why: &str) -> Option<String> {
    let words: Vec<_> = why.split_whitespace().collect();
    let line: String = words.join(" ").chars().take(LONGEST_WHY).collect();
    let line = line.trim_end_matches('.');
    (!line.is_empty()).then(|| line.to_owned())
}

fn named(of: &Watched) -> String {
    match of {
        Watched::Commit { .. } | Watched::PullRequest { .. } => format!("checks on {of}"),
        Watched::Run { .. } => format!("{of} on GitHub"),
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
        let until_ms = now + (minutes * 60_000.0) as u64;
        let (mut threads, mut all) = (vec![], Vec::<For>::new());
        for on in &wait.on {
            match on.parse::<ThreadId>() {
                Ok(id) => threads.push(id),
                Err(_) => all.push(self.on_github(thread, on).await?),
            }
        }
        if !threads.is_empty() {
            all.push(self.on_threads(thread, threads).await?);
        }
        let why = wait.why.as_deref().and_then(in_a_line);
        match (&mut all[..], why) {
            ([], None) if wait.minutes.is_none() => {
                return Err("say what to wait for in on, or how long with deadline".into());
            }
            ([], why) => {
                let lasts = || words::minutes(until_ms - now);
                all.push((Awaited::Time, why.unwrap_or_else(lasts)));
            }
            ([(Awaited::Build { .. }, text)], Some(why)) => *text = why,
            _ => {}
        }
        let texts: Vec<_> = all.iter().map(|(_, text)| text.clone()).collect();
        let ends = format!(
            "Waiting for {}. End your turn now: what happens comes as your next message.",
            words::all(&texts)
        );
        let waits = all.into_iter().map(|(what, text)| Wait {
            id: WaitId::made_at(now),
            what,
            text,
            until_ms,
        });
        let waits = waits.collect();
        let tool_call = call_id.map(|id| SavedToolCall {
            id: id.to_owned(),
            answer: ok_answer(&ends),
        });
        self.worker()
            .wait_tool(thread, waits, tool_call)
            .await
            .map_err(say)?;
        Ok(ends)
    }

    async fn on_threads(&self, thread: ThreadId, ids: Vec<ThreadId>) -> Result<For, Failure> {
        if ids.contains(&thread) {
            return Err("a thread can't wait for itself".into());
        }
        let mut titles = vec![];
        for id in &ids {
            titles.push(find(self, thread, *id).await?.summary.title);
        }
        Ok((Awaited::Threads { threads: ids }, quoted(&titles)))
    }

    async fn on_github(&self, thread: ThreadId, on: &str) -> Result<For, Failure> {
        self.uses_github()?;
        let pr = self.worker().summary(thread).map_err(say)?.pr;
        let its_checks = |number: u64| (Awaited::Checks, format!("checks on #{number}"));
        if on == "review" {
            let number = pr.ok_or("this thread has no pull request")?.number;
            return Ok((Awaited::Review, format!("a review of #{number}")));
        }
        let desk = self.clone();
        if on == "checks" {
            let is_open = |pr: &&PullRequest| matches!(pr.state, PrState::Draft | PrState::Open);
            if let Some(pr) = pr.as_ref().filter(is_open) {
                return Ok(its_checks(pr.number));
            }
            let push = meh_telemetry::blocking(move || desk.last_push(thread)).await;
            let push = push.map_err(say)?.map_err(say)?;
            return match (push, pr) {
                (Some(of), _) => Ok((Awaited::Build { of: of.clone() }, named(&of))),
                (None, Some(pr)) => Ok(its_checks(pr.number)),
                (None, None) => {
                    Err("this thread has no pull request, and hasn't pushed a commit".into())
                }
            };
        }
        let own = pr.filter(|pr| {
            let its = PrId::of_url(&pr.url);
            its.is_some() && its == PrId::of_url(on)
        });
        if let Some(own) = own {
            return Ok(its_checks(own.number));
        }
        let of = Watched::of_url(on).ok_or_else(|| {
            format!("{on} isn't a link to a run, a whole commit or a pull request on GitHub")
        })?;
        let its = meh_telemetry::blocking(move || desk.repositories_of(thread)).await;
        let its = its.map_err(say)?.map_err(say)?;
        if !its
            .iter()
            .any(|it| it.eq_ignore_ascii_case(of.repository()))
        {
            return Err(format!(
                "meh only watches this project's own repository, and not {}. Wait for some time \
                 instead, and look yourself",
                of.repository()
            )
            .into());
        }
        let text = named(&of);
        Ok((Awaited::Build { of }, text))
    }

    fn repositories_of(&self, thread: ThreadId) -> Result<Vec<String>, WorkerError> {
        let repo = self.worker().local(thread)?.repo;
        let remotes = ["origin", "upstream"].into_iter();
        let remotes = remotes.filter_map(|name| repository::remote_called(&repo, name));
        Ok(remotes.filter_map(|url| github_repository(&url)).collect())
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
            let asks = match its.question {
                Some(_) => ". Its whole question is in thread_read",
                None => "",
            };
            let is = format!("{id} \"{}\": {}{asks}", its.title, state(&listed.status));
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
            let is_on_github = summary.waits.iter().any(|wait| wait.what.is_on_github());
            if github_is_off && is_on_github {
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
