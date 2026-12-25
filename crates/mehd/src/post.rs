use crate::{
    log_error, now_ms,
    outpost::Outpost,
    store::{inbox::Letter, news},
    tools::in_another,
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{Finished, Listed, order},
};
use meh_proto::{
    event::SubthreadEnd,
    id::{ProjectId, ThreadId},
};
use std::{collections::BTreeSet, time::Duration};
use tokio::task::JoinSet;

const FIRST_RETRY: Duration = Duration::from_secs(2);
const SLOWEST_RETRY: Duration = Duration::from_secs(60);

fn next_try(tries: u32) -> Duration {
    let wait = FIRST_RETRY.saturating_mul(2_u32.saturating_pow(tries));
    wait.min(SLOWEST_RETRY)
}

impl Outpost {
    pub async fn post(self) {
        let mut sending = JoinSet::new();
        let mut busy = BTreeSet::<ThreadId>::new();
        let mut unreadable = BTreeSet::new();
        loop {
            let letters = log_error(
                "couldn't read what to tell elsewhere",
                self.worker().letters(),
            );
            let is_broken = letters.is_none();
            let mut next = is_broken.then_some(FIRST_RETRY);
            let letters = letters.unwrap_or_default();
            for n in letters.unreadable {
                if unreadable.insert(n) {
                    let error = "it isn't written in a way this mehd knows";
                    meh_telemetry::report!(error, n, "couldn't read what to tell elsewhere");
                }
            }
            for (letter, at_ms) in letters.next {
                if busy.contains(&letter.to) {
                    continue;
                }
                let wait = Duration::from_millis(at_ms.saturating_sub(now_ms()));
                if !wait.is_zero() {
                    next = Some(next.map_or(wait, |next| next.min(wait)));
                    continue;
                }
                busy.insert(letter.to);
                let outpost = self.clone();
                sending.spawn(async move {
                    let to = letter.to;
                    outpost.send_letter(letter).await;
                    to
                });
            }
            tokio::select! {
                () = self.worker().more_letters() => {}
                Some(sent) = sending.join_next(), if !sending.is_empty() => match sent {
                    Ok(to) => drop(busy.remove(&to)),
                    Err(_) => return,
                },
                () = tokio::time::sleep(next.unwrap_or_default()), if next.is_some() => {}
            }
        }
    }

    async fn send_letter(&self, letter: Letter) {
        let finished = letter.finished.clone();
        let thread = finished.thread;
        let is_for_you = self.is_for_you(&finished).await;
        let finished_by_itself = finished.end != SubthreadEnd::Stopped && !finished.waits_for_you;
        let sent = self.ask(order::Finished { finished }).await;
        let is_for_you = match &sent {
            Ok(()) => is_for_you,
            Err(why) => {
                why.kind == FailureKind::NoThread
                    && finished_by_itself
                    && self.worker().summary(thread).is_ok()
            }
        };
        if is_for_you {
            let marked = self.worker().unread(thread).await;
            log_error("couldn't mark a subthread as unread", marked);
        }
        let noted = match sent {
            Ok(()) => self.worker().letter_arrived(&letter),
            Err(error) if error.kind == FailureKind::NoThread => {
                tracing::info!("gen_ai.conversation.id" = %letter.to, "nobody is left to tell");
                self.worker().letter_arrived(&letter)
            }
            Err(error) => {
                let wait = next_try(letter.tries);
                tracing::debug!("exception.message" = %error, ?wait, "couldn't tell another device yet");
                let at_ms = now_ms() + u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
                self.worker().try_letter_again(&letter, at_ms)
            }
        };
        if log_error("couldn't note what another device was told", noted).is_none() {
            tokio::time::sleep(FIRST_RETRY).await;
        }
    }

    async fn is_for_you(&self, finished: &Finished) -> bool {
        let thread = finished.thread;
        let (Ok(project), Ok(own)) = (self.worker().project(thread), self.worker().summary(thread))
        else {
            return false;
        };
        let parent = self.known_in(project, finished.parent).await;
        let parent = parent.ok().flatten();
        !own.goes_on_by_itself()
            && parent.is_some_and(|parent| news::is_for_you(finished, &parent.summary))
    }

    async fn known_in(
        &self,
        project: ProjectId,
        thread: ThreadId,
    ) -> Result<Option<Listed>, Failure> {
        if let Ok(summary) = self.worker().summary(thread) {
            let its = self.worker().project(thread)?;
            return Ok(Some(self.listed(thread, its, summary)));
        }
        let known = self.known_in_its_group(project, thread).await?;
        Ok(known.map(|known| known.listed))
    }

    pub async fn take_news(&self, finished: Finished) -> Result<(), Failure> {
        let worker = self.worker();
        let project = worker.project(finished.parent)?;
        if worker.summary(finished.parent)?.has_expired() || worker.has_news(&finished)? {
            return Ok(());
        }
        let listed = self.known_in(project, finished.thread).await?;
        let work = match &listed {
            Some(listed) if listed.project != project => Some(in_another(self, listed)),
            Some(listed) => Some(
                match self.bring(finished.parent, finished.thread, listed).await {
                    Ok(branch) => format!("Its commits are here as {branch}."),
                    Err(error) => format!("Its commits couldn't be fetched: {error}"),
                },
            ),
            None => None,
        };
        Ok(worker.put_news(finished, work)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_tries_less_often_but_never_stops() {
        let waits = [0, 1, 4, 5, 40].map(|tries| next_try(tries).as_secs());
        assert_eq!(waits, [2, 4, 32, 60, 60]);
    }
}
