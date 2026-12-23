use super::{Desk, TRY_AGAIN};
use crate::{log_error, now_ms, words::say, worker::WorkerError};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        Report, ask,
        mismatches::{Mismatch, NumberedMismatch},
    },
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tokio::sync::{mpsc, watch};

const WAITING: &str = "mismatches";
const MOST: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Waiting {
    last: u64,
    found: Vec<NumberedMismatch>,
}

impl Waiting {
    fn has(&mut self, what: Mismatch, now_ms: u64) {
        self.found.retain(|its| its.what != what);
        self.last = now_ms.max(self.last + 1);
        let number = self.last;
        self.found.push(NumberedMismatch { number, what });
        let too_many = self.found.len().saturating_sub(MOST);
        self.found.drain(..too_many);
    }

    fn are_told_through(&mut self, number: u64) {
        self.found.retain(|its| its.number > number);
    }
}

#[derive(Default)]
pub struct Found {
    changing: Mutex<()>,
    more: watch::Sender<()>,
}

impl Desk {
    fn change_waiting(&self, change: impl FnOnce(&mut Waiting)) -> Result<(), WorkerError> {
        let _one = self.0.found.changing.lock().unwrap();
        let had: Waiting = self.worker().setting(WAITING)?;
        let mut waiting = had.clone();
        change(&mut waiting);
        match waiting == had {
            true => Ok(()),
            false => self.worker().set_setting(WAITING, &waiting),
        }
    }

    pub fn found_a_mismatch(&self, what: Mismatch) {
        tracing::warn!(?what, "files of a skill aren't what they were");
        let saved = self.change_waiting(|waiting| waiting.has(what, now_ms()));
        log_error("couldn't note that a skill isn't what it was", saved);
        self.0.found.more.send_replace(());
    }

    pub(super) async fn hand_over_mismatches(&self, gateway: mpsc::Sender<Report>) {
        let mut more = self.0.found.more.subscribe();
        let handing_over = async {
            loop {
                match self.hand_over_what_waits().await {
                    Ok(()) if more.changed().await.is_err() => return,
                    Ok(()) => {}
                    Err(error) if error.kind == FailureKind::TooOld => return,
                    Err(error) => {
                        tracing::warn!("exception.message" = %error, "couldn't hand over what it found");
                        tokio::time::sleep(TRY_AGAIN).await;
                    }
                }
            }
        };
        tokio::select! {
            () = handing_over => {}
            () = gateway.closed() => {}
        }
    }

    async fn hand_over_what_waits(&self) -> Result<(), Failure> {
        let waiting: Waiting = self.worker().setting(WAITING).map_err(say)?;
        if waiting.found.is_empty() {
            return Ok(());
        }
        let found = waiting.found;
        let through = self.ask(ask::Mismatches { found }).await?;
        let told = self.change_waiting(|waiting| waiting.are_told_through(through));
        Ok(told.map_err(say)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::SkillsFrom;

    fn copy_of(name: &str) -> Mismatch {
        Mismatch::Copy {
            from: SkillsFrom::Repository("acme/skills".into()),
            name: Some(name.to_owned()),
        }
    }

    #[test]
    fn whats_found_waits_once_and_only_what_was_told_goes() {
        let mut waiting = Waiting::default();
        for name in ["one", "one", "two"] {
            waiting.has(copy_of(name), 5);
        }
        let numbers =
            |waiting: &Waiting| -> Vec<_> { waiting.found.iter().map(|its| its.number).collect() };
        assert_eq!(numbers(&waiting), [6, 7], "the last time counts");
        waiting.are_told_through(6);
        assert_eq!(numbers(&waiting), [7], "it came while the first was told");
        waiting.are_told_through(7);
        waiting.has(copy_of("one"), 5);
        assert_eq!(numbers(&waiting), [8], "a number never comes back");
        for n in 0..2 * MOST {
            waiting.has(copy_of(&n.to_string()), 5);
        }
        assert_eq!(waiting.found.len(), MOST);
        assert_eq!(waiting.found.last().unwrap().what, copy_of("199"));
    }
}
