use super::{
    Actor,
    event_commit::{cut_off_by, failed},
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
    formatting,
    thread::{Summary, WaitsForYou},
};
use std::{collections::BTreeSet, sync::atomic::Ordering, time::Duration};

pub(in crate::worker) const MAX_INTERRUPTION_RETRIES: usize = 3;
const RETRY_WINDOW_MS: u64 = 60 * 60 * 1000;
const RETRY_DELAYS: [Duration; MAX_INTERRUPTION_RETRIES] = if cfg!(test) {
    [Duration::ZERO; MAX_INTERRUPTION_RETRIES]
} else {
    [
        Duration::ZERO,
        Duration::from_secs(10),
        Duration::from_secs(60),
    ]
};
const MAX_STEP_PREVIEW_CHARS: usize = 200;
const MAX_UNFINISHED_STEPS: usize = 5;

pub fn had_active_work(summary: &Summary, handed: &[String]) -> bool {
    summary.as_stored().running || has_background_work(summary) || !handed.is_empty()
}

fn has_background_work(summary: &Summary) -> bool {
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
        let is_on_its_way = !self.handed.is_empty() && !self.is_paused_or_signed_out() && !is_held;
        let is_open = self.summary.archived.is_none() && !self.has_ended();
        is_open && (self.summary.as_stored().running || is_on_its_way)
    }

    pub(super) async fn detach_for_restart(&mut self) {
        self.is_quitting = true;
        self.cancel_forms();
        self.finish_unpacking().await;
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
        self.catch_up().await;
        self.process.is_left().await;
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
    }

    pub(super) async fn stop_for_shutdown(&mut self) {
        self.is_quitting = true;
        self.cancel_forms();
        self.finish_unpacking().await;
        if let Err(error) = self.write_unsaved() {
            self.report(&error);
        }
        self.catch_up().await;
        if self.was_working() {
            let mut local = self.next_local();
            let mut change = self.pause_or_finish_stop(&mut local, CutOff::Meh, Duration::ZERO);
            change.local = Some(local);
            self.happened(change);
            self.halt().await;
        } else if self.process.is_starting() {
            self.halt().await;
        }
    }

    pub(super) fn handle_agent_disconnect(&mut self, error: Option<String>) {
        if self.was_working() {
            self.traced.span().in_scope(|| {
                tracing::error!(
                    "gen_ai.conversation.id" = %self.thread,
                    "an agent stopped unexpectedly"
                );
            });
        }
        self.recover_after_disconnect(CutOff::Agent, error);
    }

    fn clear_agent_state(&mut self, local: &mut Local) {
        self.cancel_calls();
        self.native = None;
        self.drops_its_interrupt(local);
        local.accounting.interrupted();
        if let Some(counted) = self.process.leave() {
            local.counted = counted;
        }
        self.wake_waiting_saved();
    }

    pub(super) fn detach_agent(&mut self) {
        let mut local = self.next_local();
        self.clear_agent_state(&mut local);
        let mut change = self.record_lost_background_work(CutOff::Agent, false);
        change.local = Some(local);
        self.happened(change);
    }

    pub(in crate::worker) fn recover_after_disconnect(
        &mut self,
        by: CutOff,
        error: Option<String>,
    ) {
        let mut local = self.next_local();
        if local.must_forget_secrets && self.try_forget_secrets() {
            local.must_forget_secrets = false;
        }
        self.clear_agent_state(&mut local);
        let was_working = self.was_working();
        if !was_working && !has_background_work(&self.summary) {
            return self.keep(local);
        }
        let Some(wait) = next_retry_delay(&mut local) else {
            let error = error.unwrap_or_else(|| {
                let what = match by {
                    CutOff::Agent => "The agent stopped unexpectedly",
                    CutOff::Meh | CutOff::Unknown => "This thread was running when meh restarted",
                };
                what.to_owned()
            });
            return self.halt_after_repeated_interruptions(local, by, &error);
        };
        let goes_on = !local.hold.is_stopping() && self.summary.archived.is_none();
        let mut change = self.record_lost_background_work(by, goes_on);
        let is_held = local.hold.why().is_some();
        local.hold.next_turn_is_free |= goes_on && !is_held && !change.items.is_empty();
        if was_working {
            change.and(self.pause_or_finish_stop(&mut local, by, wait));
        }
        change.local = Some(local);
        self.happened(change);
    }

    fn pause_or_finish_stop(&mut self, local: &mut Local, by: CutOff, wait: Duration) -> Change {
        local.accounting.interrupted();
        if local.hold.is_stopping() {
            return self.ends_with(local, None);
        }
        local.hold.next_turn_is_free |= self.summary.as_stored().running;
        let wait = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        Change {
            events: vec![cut_off_by(by, now_ms() + wait)],
            items: self.resume_items_for_session(local, by),
            ..Change::default()
        }
    }

    fn resume_items_for_session(&self, local: &Local, by: CutOff) -> Vec<ItemChange> {
        let why = match by {
            CutOff::Agent => GoesOn::AgentStopped,
            CutOff::Meh | CutOff::Unknown => GoesOn::MehRestarted,
        };
        local
            .session
            .iter()
            .map(|_| self.queue_resume_item(why))
            .collect()
    }

    pub(super) fn queue_resume_item(&self, why: GoesOn) -> ItemChange {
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
        let steps: BTreeSet<_> = steps
            .iter()
            .map(|step| truncate_step_preview(step))
            .collect();
        steps.into_iter().take(MAX_UNFINISHED_STEPS).collect()
    }

    pub(super) fn halt_after_repeated_interruptions(
        &mut self,
        mut local: Local,
        by: CutOff,
        error: &str,
    ) {
        let was_working = self.was_working();
        let mut change = self.record_lost_background_work(by, false);
        if was_working && local.hold.is_stopping() {
            change.and(self.pause_or_finish_stop(&mut local, by, Duration::ZERO));
        } else if was_working {
            let error = error.trim_end_matches('.');
            let error = format!(
                "{error}. This thread was interrupted repeatedly. Send a message to continue."
            );
            change
                .items
                .extend(self.resume_items_for_session(&local, by));
            let (choice, usage) = self.settle_forced_usage(&mut local);
            change.turn_choice = Some(choice);
            change.events.push(failed(&error, usage));
            local.hold.set(WaitsForYou::CutOff);
        }
        change.local = Some(local);
        self.happened(change);
    }

    fn record_lost_background_work(&self, by: CutOff, starts: bool) -> Change {
        let says = match by {
            CutOff::Agent => "The agent stopped while this ran in the background",
            CutOff::Meh | CutOff::Unknown => "meh restarted while this ran in the background",
        };
        self.clear_background_work_with_reason(by, Some(says), true, starts)
    }

    pub(super) fn clear_background_work(&self, says: Option<&str>) -> Change {
        self.clear_background_work_with_reason(CutOff::Unknown, says, false, false)
    }

    fn clear_background_work_with_reason(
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
            let text = format!("{says}: {}.", formatting::all(&ran));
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

fn next_retry_delay(local: &mut Local) -> Option<Duration> {
    let now = now_ms();
    let cut_offs = &mut local.cut_offs;
    cut_offs.retain(|at_ms| now.saturating_sub(*at_ms) < RETRY_WINDOW_MS);
    let wait = RETRY_DELAYS.get(cut_offs.len()).copied();
    if wait.is_some() {
        cut_offs.push(now);
    }
    wait
}

fn truncate_step_preview(step: &str) -> String {
    let line = step.lines().next().unwrap_or_default();
    let mut short: String = line.chars().take(MAX_STEP_PREVIEW_CHARS).collect();
    if short.len() < step.len() {
        short.push('…');
    }
    short
}
