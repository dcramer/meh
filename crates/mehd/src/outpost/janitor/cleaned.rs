use crate::{now_ms, outpost::Outpost, worker::WorkerError};
use meh_link::disk::{CLEAN_UPS_KEPT_MS, CleanUp, Why};
use meh_proto::id::ThreadId;
use std::collections::BTreeSet;

const CLEANED: &str = "cleaned";
const MOST: usize = 500;

fn forget_old(cleaned: &mut Vec<CleanUp>, now_ms: u64) {
    cleaned.retain(|it| now_ms.saturating_sub(it.at_ms) < CLEAN_UPS_KEPT_MS);
    let too_many = cleaned.len().saturating_sub(MOST);
    cleaned.drain(..too_many);
}

impl Outpost {
    pub(super) fn note_a_clean_up(
        &self,
        thread: ThreadId,
        why: Why,
        at_ms: u64,
    ) -> Result<(), WorkerError> {
        let sizes = self.folder_sizes().unwrap_or_default();
        let taken = sizes.get(&thread).cloned().unwrap_or_default();
        let extensions = taken.extensions.iter();
        let extensions = extensions.filter(|(_, its)| its.goes_bytes > 0);
        self.change_cleaned(at_ms, |cleaned| {
            let before = cleaned.iter_mut().filter(|it| it.thread == thread);
            before.for_each(|it| it.came_back = true);
            cleaned.push(CleanUp {
                thread,
                at_ms,
                why,
                bytes: taken.goes_bytes(),
                extensions: extensions.map(|(id, _)| id.clone()).collect(),
                came_back: false,
            });
        })
    }

    pub fn note_what_came_back(&self) -> Result<(), WorkerError> {
        let cleaned: Vec<CleanUp> = self.worker().setting(CLEANED)?;
        let gone = cleaned.iter().filter(|it| !it.came_back);
        let gone = gone.map(|it| it.thread).collect();
        let there = self.worker().look_up(|reads| reads.these(&gone))?;
        let there = there.into_iter().filter(|(_, _, local)| !local.removed);
        let back: BTreeSet<_> = there.map(|(thread, ..)| thread).collect();
        self.change_cleaned(now_ms(), |cleaned| {
            let back = cleaned.iter_mut().filter(|it| back.contains(&it.thread));
            back.for_each(|it| it.came_back = true);
        })
    }

    fn change_cleaned(
        &self,
        now_ms: u64,
        change: impl FnOnce(&mut Vec<CleanUp>),
    ) -> Result<(), WorkerError> {
        let had: Vec<CleanUp> = self.worker().setting(CLEANED)?;
        let mut cleaned = had.clone();
        change(&mut cleaned);
        forget_old(&mut cleaned, now_ms);
        if cleaned != had {
            self.worker().set_setting(CLEANED, &cleaned)?;
        }
        self.has_cleaned(cleaned);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_ups_are_kept_for_a_month_and_the_newest_when_there_are_many() {
        let thread = ThreadId::made_at(1);
        let clean_up = |at_ms| CleanUp {
            thread,
            at_ms,
            why: Why::Unused,
            bytes: 1,
            extensions: vec![],
            came_back: false,
        };
        let mut few = vec![clean_up(0), clean_up(1)];
        forget_old(&mut few, CLEAN_UPS_KEPT_MS);
        assert_eq!(few, [clean_up(1)]);
        let mut many: Vec<_> = (0..MOST as u64 + 2).map(clean_up).collect();
        forget_old(&mut many, 10);
        assert_eq!((many.len(), many[0].at_ms), (MOST, 2));
    }
}
