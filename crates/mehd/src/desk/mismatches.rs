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
use std::{collections::BTreeSet, sync::Mutex};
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
    fn has(&mut self, what: Mismatch, now_ms: u64) -> u64 {
        self.found.retain(|its| !its.what.is_about_the_same(&what));
        self.last = now_ms.max(self.last + 1);
        let number = self.last;
        self.found.push(NumberedMismatch { number, what });
        let too_many = self.found.len().saturating_sub(MOST);
        self.found.drain(..too_many);
        number
    }

    fn was_put_back(&mut self, number: u64) {
        let mut found = self.found.iter_mut();
        if let Some(its) = found.find(|its| its.number == number)
            && let Mismatch::Files { was_put_back, .. } = &mut its.what
        {
            *was_put_back = true;
        }
    }

    fn before(self, open: Option<u64>) -> Vec<NumberedMismatch> {
        let found = self.found.into_iter();
        let is_over = |its: &NumberedMismatch| open.is_none_or(|open| its.number < open);
        found.filter(is_over).collect()
    }

    fn are_told_through(&mut self, number: u64) {
        self.found.retain(|its| its.number > number);
    }
}

#[derive(Default)]
pub struct Found {
    putting_back: Mutex<BTreeSet<u64>>,
    more: watch::Sender<()>,
}

pub struct PutsBack<'a> {
    desk: &'a Desk,
    number: Option<u64>,
}

impl PutsBack<'_> {
    pub fn worked(self) {
        let Some(number) = self.number else { return };
        let mark = |waiting: &mut Waiting, _: &mut _| waiting.was_put_back(number);
        let saved = self.desk.change_waiting(mark);
        log_error("couldn't note that a skill was put back", saved);
    }
}

impl Drop for PutsBack<'_> {
    fn drop(&mut self) {
        let found = &self.desk.0.found;
        if let Some(number) = &self.number {
            found.putting_back.lock().unwrap().remove(number);
        }
        found.more.send_replace(());
    }
}

impl Desk {
    fn change_waiting<T>(
        &self,
        change: impl FnOnce(&mut Waiting, &mut BTreeSet<u64>) -> T,
    ) -> Result<T, WorkerError> {
        let mut putting_back = self.0.found.putting_back.lock().unwrap();
        let had: Waiting = self.worker().setting(WAITING)?;
        let (mut waiting, mut now) = (had.clone(), putting_back.clone());
        let its = change(&mut waiting, &mut now);
        if waiting != had {
            self.worker().set_setting(WAITING, &waiting)?;
        }
        *putting_back = now;
        Ok(its)
    }

    pub fn found_a_mismatch(&self, what: Mismatch) {
        tracing::warn!(?what, "files of a skill aren't what they were");
        let saved = self.change_waiting(|waiting, _| waiting.has(what, now_ms()));
        log_error("couldn't note that a skill isn't what it was", saved);
        self.0.found.more.send_replace(());
    }

    pub fn puts_back(&self, what: Mismatch) -> PutsBack<'_> {
        tracing::warn!(?what, "files of a skill aren't what they were");
        let saved = self.change_waiting(|waiting, putting_back| {
            let number = waiting.has(what, now_ms());
            putting_back.insert(number);
            number
        });
        let number = log_error("couldn't note that a skill isn't what it was", saved);
        PutsBack { desk: self, number }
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
        let found = self.change_waiting(|waiting, putting_back| {
            waiting.clone().before(putting_back.first().copied())
        });
        let found = found.map_err(say)?;
        if found.is_empty() {
            return Ok(());
        }
        let through = self.ask(ask::Mismatches { found }).await?;
        let told = self.change_waiting(|waiting, _| waiting.are_told_through(through));
        Ok(told.map_err(say)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{api::mismatches::Was, shared::SkillsFrom};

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

    #[test]
    fn a_skill_changed_again_and_again_takes_one_place_and_keeps_its_number_once_put_back() {
        let changed = |line: &str| {
            let from = SkillsFrom::Repository("acme/skills".into());
            let mut its = Mismatch::of_files(from, "ship", [("a.md".into(), Was::Changed)]);
            if let Mismatch::Files { text, .. } = &mut its {
                text.insert("a.md".into(), vec![line.to_owned()]);
            }
            its
        };
        let mut waiting = Waiting::default();
        waiting.has(copy_of("ship"), 5);
        for line in ["+ one", "+ two"] {
            waiting.has(changed(line), 5);
        }
        assert_eq!(waiting.found.len(), 2);
        waiting.was_put_back(waiting.last - 1);
        assert_eq!(
            waiting.found.last().unwrap().what,
            changed("+ two"),
            "that one was replaced"
        );
        waiting.was_put_back(waiting.last);
        let open = Some(waiting.last);
        assert_eq!(
            waiting.clone().before(open).len(),
            1,
            "it's told once it's over"
        );
        assert_eq!(waiting.clone().before(None).len(), 2);
        let its = waiting.found.last().unwrap();
        assert_eq!(its.number, waiting.last);
        let Mismatch::Files {
            text, was_put_back, ..
        } = &its.what
        else {
            panic!("it's about files");
        };
        assert_eq!((&text["a.md"][0][..], *was_put_back), ("+ two", true));
    }
}
