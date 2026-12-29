use crate::{
    local_device::LocalDevice,
    log_error, now_ms,
    store::{inbox::Letter, subthread_summary},
    tools::in_another,
};
use meh_link::{
    api::{Finished, Listed, gateway_rpc},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    event::SubthreadEnd,
    id::{ProjectId, ThreadId},
};
use std::{collections::BTreeSet, time::Duration};
use tokio::task::JoinSet;

const INITIAL_RETRY_DELAY: Duration = Duration::from_secs(2);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

fn retry_delay(attempts: u32) -> Duration {
    let wait = INITIAL_RETRY_DELAY.saturating_mul(2_u32.saturating_pow(attempts));
    wait.min(MAX_RETRY_DELAY)
}

impl LocalDevice {
    pub async fn deliver_subthread_notifications(self) {
        let mut sending = JoinSet::new();
        let mut busy = BTreeSet::<ThreadId>::new();
        let mut unreadable = BTreeSet::new();
        loop {
            let letters = log_error(
                "couldn't read what to tell elsewhere",
                self.worker().letters(),
            );
            let is_broken = letters.is_none();
            let mut next = is_broken.then_some(INITIAL_RETRY_DELAY);
            let letters = letters.unwrap_or_default();
            for n in letters.unreadable {
                if unreadable.insert(n) {
                    let error = "it isn't written in a way this mehd knows";
                    meh_telemetry::report!(error, n, "couldn't read what to tell elsewhere");
                }
            }
            for (letter, at_ms) in letters.next {
                if busy.contains(&letter.finished.parent) {
                    continue;
                }
                let wait = Duration::from_millis(at_ms.saturating_sub(now_ms()));
                if !wait.is_zero() {
                    next = Some(next.map_or(wait, |next| next.min(wait)));
                    continue;
                }
                busy.insert(letter.finished.parent);
                let local_device = self.clone();
                sending.spawn(async move {
                    let to = letter.finished.parent;
                    local_device.send_subthread_notification(letter).await;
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

    async fn send_subthread_notification(&self, letter: Letter) {
        let finished = letter.finished.clone();
        let thread = finished.thread;
        let mark_unread = self.should_mark_unread(&finished).await;
        let finished_by_itself = finished.end != SubthreadEnd::Stopped && !finished.waits_for_you;
        let sent = self.ask(gateway_rpc::Finished { finished }).await;
        let mark_unread = match &sent {
            Ok(()) => mark_unread,
            Err(why) => {
                why.kind == RpcErrorKind::NoThread
                    && finished_by_itself
                    && self.worker().summary(thread).is_ok()
            }
        };
        if mark_unread {
            let marked = self.worker().unread(thread).await;
            log_error("couldn't mark a subthread as unread", marked);
        }
        let noted = match sent {
            Ok(()) => self.worker().letter_arrived(&letter),
            Err(error) if error.kind == RpcErrorKind::NoThread => {
                tracing::info!("gen_ai.conversation.id" = %letter.finished.parent, "nobody is left to tell");
                self.worker().letter_arrived(&letter)
            }
            Err(error) => {
                let wait = retry_delay(letter.tries);
                tracing::debug!("exception.message" = %error, ?wait, "couldn't tell another device yet");
                let at_ms = now_ms() + u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
                self.worker().try_letter_again(&letter, at_ms)
            }
        };
        if log_error("couldn't note what another device was told", noted).is_none() {
            tokio::time::sleep(INITIAL_RETRY_DELAY).await;
        }
    }

    async fn should_mark_unread(&self, finished: &Finished) -> bool {
        let thread = finished.thread;
        let (Ok(project), Ok(own)) = (self.worker().project(thread), self.worker().summary(thread))
        else {
            return false;
        };
        let parent = self.find_thread(project, finished.parent).await;
        let parent = parent.ok().flatten();
        !own.goes_on_by_itself()
            && parent.is_some_and(|parent| subthread_summary::is_for_you(finished, &parent.summary))
    }

    async fn find_thread(
        &self,
        project: ProjectId,
        thread: ThreadId,
    ) -> Result<Option<Listed>, RpcError> {
        if let Ok(summary) = self.worker().summary(thread) {
            let its = self.worker().project(thread)?;
            return Ok(Some(self.list_thread(thread, its, summary)));
        }
        let known = self.lookup_thread_in_group(project, thread).await?;
        Ok(known.map(|known| known.listed))
    }

    pub async fn receive_subthread_notification(&self, finished: Finished) -> Result<(), RpcError> {
        let worker = self.worker();
        let project = worker.project(finished.parent)?;
        if worker.summary(finished.parent)?.has_expired() || worker.has_news(&finished)? {
            return Ok(());
        }
        let listed = self.find_thread(project, finished.thread).await?;
        let work = match &listed {
            Some(listed) if listed.project != project => Some(in_another(self, listed)),
            Some(listed) => Some(
                match self
                    .fetch_remote_commits(finished.parent, finished.thread, listed)
                    .await
                {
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
        let waits = [0, 1, 4, 5, 40].map(|attempts| retry_delay(attempts).as_secs());
        assert_eq!(waits, [2, 4, 32, 60, 60]);
    }
}
