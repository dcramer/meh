use super::{
    Actor,
    writing::{cut_off_by, failed},
};
use crate::{
    now_ms,
    store::{
        Change, Local,
        inbox::{Body, GO_ON, GoesOn, Id, ItemChange, NewItem},
    },
};
use meh_proto::{
    event::{CutOff, EventKind},
    thread::{Summary, WaitsForYou},
    words,
};
use std::{collections::BTreeSet, sync::atomic::Ordering, time::Duration};

pub(in crate::worker) const MOST_CUT_OFFS: usize = 3;
const WITHIN_MS: u64 = 60 * 60 * 1000;
const WAITS: [Duration; MOST_CUT_OFFS] = if cfg!(test) {
    [Duration::ZERO; MOST_CUT_OFFS]
} else {
    [
        Duration::ZERO,
        Duration::from_secs(10),
        Duration::from_secs(60),
    ]
};
const LONGEST_STEP: usize = 200;
const MOST_STEPS: usize = 5;

pub fn was_at_work(summary: &Summary, handed: &[String]) -> bool {
    summary.as_stored().running || has_left_something(summary) || !handed.is_empty()
}

fn has_left_something(summary: &Summary) -> bool {
    !summary.background.is_empty() || !summary.wake_ups.is_empty()
}

impl Actor {
    pub(super) fn account_is_ready(&self) -> bool {
        let shared = &self.shared;
        shared.without_account.lock().unwrap().insert(self.thread);
        let is_ready = shared.knows_accounts.load(Ordering::SeqCst)
            || shared.catalog.is_ready(self.summary.profile);
        if is_ready {
            shared.without_account.lock().unwrap().remove(&self.thread);
        }
        is_ready
    }

    fn was_working(&self) -> bool {
        let hold = &self.local.hold;
        let is_held = hold.why().is_some() || hold.is_stopping();
        let is_on_its_way = !self.handed.is_empty() && !self.is_put_off() && !is_held;
        let is_open = self.summary.archived.is_none() && !self.has_ended();
        is_open && (self.summary.as_stored().running || is_on_its_way)
    }

    pub(super) async fn detach_for_restart(&mut self) {
        self.is_quitting = true;
        self.finish_unpacking().await;
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
        self.catch_up().await;
        self.process.is_left().await;
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
        self.wake_all_waiting_saved();
    }

    pub(super) async fn stop_for_now(&mut self) {
        self.is_quitting = true;
        self.finish_unpacking().await;
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
        self.catch_up().await;
        if self.was_working() {
            let mut local = self.next_local();
            let mut change = self.pause_or_stop(&mut local, CutOff::Meh, Duration::ZERO);
            change.local = Some(local);
            self.happened(change);
            self.halt().await;
        } else if self.process.is_starting() {
            self.halt().await;
        }
    }

    pub(super) fn agent_was_cut_off(&mut self, error: Option<String>) {
        if self.was_working() {
            self.traced.span().in_scope(|| {
                tracing::error!(
                    "gen_ai.conversation.id" = %self.thread,
                    "an agent stopped unexpectedly"
                );
            });
        }
        self.was_cut_off(CutOff::Agent, error);
    }

    fn forget_agent(&mut self, local: &mut Local) {
        self.native = None;
        self.drops_its_interrupt(local);
        if let Some(counted) = self.process.leave() {
            local.counted = counted;
        }
        self.wake_waiting_saved();
    }

    pub(super) fn leave_agent(&mut self, mut change: Change) {
        let mut local = self.next_local();
        self.forget_agent(&mut local);
        change.and(self.lose(CutOff::Agent, false));
        change.local = Some(local);
        self.happened(change);
    }

    pub(in crate::worker) fn was_cut_off(&mut self, by: CutOff, error: Option<String>) {
        let mut local = self.next_local();
        self.forget_agent(&mut local);
        let was_working = self.was_working();
        if !was_working && !has_left_something(&self.summary) {
            return self.keep(local);
        }
        let Some(wait) = wait_after_another(&mut local) else {
            let error = error.unwrap_or_else(|| {
                let what = match by {
                    CutOff::Agent => "The agent stopped unexpectedly",
                    CutOff::Meh | CutOff::Unknown => "This was running when meh restarted",
                };
                what.to_owned()
            });
            return self.give_up(local, by, &error);
        };
        let goes_on = !local.hold.is_stopping() && self.summary.archived.is_none();
        let mut change = self.lose(by, goes_on);
        let is_held = local.hold.why().is_some();
        local.hold.next_turn_is_free |= goes_on && !is_held && !change.items.is_empty();
        if was_working {
            change.and(self.pause_or_stop(&mut local, by, wait));
        }
        change.local = Some(local);
        self.happened(change);
    }

    fn pause_or_stop(&mut self, local: &mut Local, by: CutOff, wait: Duration) -> Change {
        if local.hold.is_stopping() {
            return self.ends_with(&local.hold, None);
        }
        local.hold.next_turn_is_free |= self.summary.as_stored().running;
        let wait = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        Change {
            events: vec![cut_off_by(by, now_ms() + wait)],
            items: self.what_to_say_again(local, by),
            ..Change::default()
        }
    }

    fn what_to_say_again(&self, local: &Local, by: CutOff) -> Vec<ItemChange> {
        let why = match by {
            CutOff::Agent => GoesOn::AgentStopped,
            CutOff::Meh | CutOff::Unknown => GoesOn::MehRestarted,
        };
        local.session.iter().map(|_| self.go_on(why)).collect()
    }

    pub(super) fn go_on(&self, why: GoesOn) -> ItemChange {
        let steps = match why {
            GoesOn::MehRestarted | GoesOn::AgentStopped => self.unfinished_steps(),
            GoesOn::LimitIsOver | GoesOn::LimitMayBeOver | GoesOn::SignedIn => vec![],
        };
        ItemChange::Put {
            item: NewItem {
                id: Id::NextOf(GO_ON.to_owned()),
                body: Body::GoOn { why, steps },
                starts: true,
            },
            shown_by: None,
        }
    }

    fn unfinished_steps(&self) -> Vec<String> {
        let store = &self.shared.store;
        let steps = store.with(|store| store.unfinished_steps(self.thread).unwrap_or_default());
        let steps: BTreeSet<_> = steps.iter().map(|step| shortened(step)).collect();
        steps.into_iter().take(MOST_STEPS).collect()
    }

    pub(super) fn give_up(&mut self, mut local: Local, by: CutOff, error: &str) {
        let was_working = self.was_working();
        let mut change = self.lose(by, false);
        if was_working && local.hold.is_stopping() {
            change.and(self.pause_or_stop(&mut local, by, Duration::ZERO));
        } else if was_working {
            let error = error.trim_end_matches('.');
            let error = format!("{error}. It keeps being cut off, so now it waits for you.");
            change.items.extend(self.what_to_say_again(&local, by));
            change.events.push(failed(&error));
            local.hold.set(WaitsForYou::CutOff);
        }
        change.local = Some(local);
        self.happened(change);
    }

    fn lose(&self, by: CutOff, starts: bool) -> Change {
        let says = match by {
            CutOff::Agent => "The agent stopped while this ran in the background",
            CutOff::Meh | CutOff::Unknown => "meh restarted while this ran in the background",
        };
        self.leave_behind(by, Some(says), true, starts)
    }

    pub(super) fn what_it_leaves(&self, says: Option<&str>) -> Change {
        self.leave_behind(CutOff::Unknown, says, false, false)
    }

    fn leave_behind(
        &self,
        by: CutOff,
        says: Option<&str>,
        tells_what_ran: bool,
        starts: bool,
    ) -> Change {
        let mut change = Change::default();
        let ran = self.summary.background.iter();
        let ran: Vec<_> = ran.map(|task| task.subject.clone()).collect();
        let wake_ups = &self.summary.wake_ups;
        let plans = (!wake_ups.is_empty()).then(|| {
            let texts = wake_ups.iter().map(|wake_up| wake_up.text.clone());
            texts.filter(|text| !text.is_empty()).collect::<Vec<_>>()
        });
        let has_plans = plans.is_some();
        if !ran.is_empty() {
            change.events.push(EventKind::Background { tasks: vec![] });
        }
        if has_plans {
            change.events.push(EventKind::WakeUps { wake_ups: vec![] });
        }
        if let Some(says) = says.filter(|_| !ran.is_empty()) {
            let text = format!("{says}: {}.", words::all(&ran));
            change.events.push(EventKind::note(text));
        }
        let background = if tells_what_ran { ran } else { vec![] };
        if !background.is_empty() || has_plans {
            let body = Body::Lost {
                by,
                background,
                plans,
            };
            let id = Id::OfItsLine("lost");
            let goes_on = has_plans || self.summary.waits_for_its_background();
            let starts = starts && goes_on;
            change.items.push(ItemChange::Put {
                item: NewItem { id, body, starts },
                shown_by: Some(0),
            });
        }
        change
    }
}

fn wait_after_another(local: &mut Local) -> Option<Duration> {
    let now = now_ms();
    let cut_offs = &mut local.cut_offs;
    cut_offs.retain(|at_ms| now.saturating_sub(*at_ms) < WITHIN_MS);
    let wait = WAITS.get(cut_offs.len()).copied();
    if wait.is_some() {
        cut_offs.push(now);
    }
    wait
}

fn shortened(step: &str) -> String {
    let line = step.lines().next().unwrap_or_default();
    let mut short: String = line.chars().take(LONGEST_STEP).collect();
    if short.len() < step.len() {
        short.push('…');
    }
    short
}
