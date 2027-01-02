use super::{Actor, delivery::delivered_event};
use crate::{
    adapter::{Asks, Known},
    store::{
        Change, Local,
        inbox::{GO_ON, Item, ItemChange, PAST, may_be_in_a_session},
    },
};
use meh_proto::{event::CutOff, thread::WaitsForYou};
use std::{future::Future, pin::Pin, time::Duration};
use tokio::time::Instant;

pub(in crate::worker) const READ_ACK_TIMEOUT: Duration = Duration::from_secs(30);

const NEVER_READ_IT: &str = "The agent didn't receive the message";

pub(super) type ProbeResult = Result<Known, String>;

pub(super) struct SessionProbe {
    handovers: Vec<String>,
    result: Pin<Box<dyn Future<Output = ProbeResult> + Send>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeliveryVerdict {
    Received,
    NotReceived,
    Unknown,
}

fn delivery_verdict(handover: &str, result: &ProbeResult, is_new_session: bool) -> DeliveryVerdict {
    match result {
        _ if !may_be_in_a_session(handover) => DeliveryVerdict::Unknown,
        Err(_) => DeliveryVerdict::Unknown,
        Ok(Known::NoSession) if is_new_session => DeliveryVerdict::NotReceived,
        Ok(Known::NoSession) => DeliveryVerdict::Unknown,
        Ok(Known::Has { handovers, .. }) if handovers.iter().any(|it| it == handover) => {
            DeliveryVerdict::Received
        }
        Ok(Known::Has {
            would_show_the_rest: true,
            ..
        }) => DeliveryVerdict::NotReceived,
        Ok(Known::Has { .. }) => DeliveryVerdict::Unknown,
    }
}

struct HandoverCheck {
    handover: String,
    items: Vec<Item>,
    verdict: DeliveryVerdict,
}

impl HandoverCheck {
    fn receipt_unconfirmed(&self) -> bool {
        self.verdict != DeliveryVerdict::Received
    }
}

impl Actor {
    pub(super) fn needs_session_probe(&self) -> bool {
        self.process.is_gone() && self.was_told()
    }

    pub(super) fn first_unread_handover(&self) -> Option<&String> {
        self.handed
            .iter()
            .find(|handover| may_be_in_a_session(handover))
    }

    pub(super) fn read_ack_deadline(&mut self) -> Option<Instant> {
        let is_idle = self.process.is_running() && !self.summary.as_stored().running;
        let is_unread = is_idle && self.first_unread_handover().is_some();
        let from_now = || Instant::now() + READ_ACK_TIMEOUT;
        let at = self.read_ack_deadline_at.unwrap_or_else(from_now);
        self.read_ack_deadline_at = is_unread.then_some(at);
        self.read_ack_deadline_at
    }

    pub(super) fn handle_read_ack_timeout(&mut self) {
        self.read_ack_deadline_at = None;
        tracing::warn!(
            "gen_ai.conversation.id" = %self.thread,
            "an agent never said that it read what it was told, so its session is asked"
        );
        self.recover_after_disconnect(CutOff::Agent, Some(NEVER_READ_IT.to_owned()));
        self.look_soon(false);
    }

    pub(super) fn probe_session(&mut self) {
        let mut handovers = self.handed.clone();
        handovers.extend(self.local.just_heard.clone());
        let mut asked = handovers.clone();
        asked.retain(|handover| may_be_in_a_session(handover));
        let session = self.local.session.clone().filter(|_| !asked.is_empty());
        let Some(session) = session else {
            let nothing_to_ask = Err("it has no session".to_owned());
            return self.apply_probe_result(handovers, &nothing_to_ask);
        };
        let catalog = self.shared.catalog.clone();
        let store = &self.shared.store;
        let last_known = store.with(|store| store.last_heard(self.thread, &handovers));
        let asks = Asks {
            thread: self.thread,
            profile: self.summary.profile,
            session,
            handovers: asked,
            last_known: last_known.unwrap_or_default(),
        };
        let is_left = self.process.is_left();
        let result = Box::pin(async move {
            is_left.await;
            catalog.ask(&asks).await
        });
        self.session_probe = Some(SessionProbe { handovers, result });
    }

    pub(super) fn handle_probe_result(&mut self, result: &ProbeResult) {
        let Some(probe) = self.session_probe.take() else {
            return;
        };
        match result {
            Ok(known) => tracing::info!(
                "gen_ai.conversation.id" = %self.thread,
                known = ?known,
                "asked a session what it heard"
            ),
            Err(error) => tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                "exception.message" = %error,
                "a session can't say what it heard"
            ),
        }
        self.apply_probe_result(probe.handovers, result);
    }

    fn apply_probe_result(&mut self, handovers: Vec<String>, result: &ProbeResult) {
        let mut local = self.next_local();
        let checks = handovers.into_iter().map(|handover| HandoverCheck {
            items: self.told_in(&handover),
            verdict: delivery_verdict(&handover, result, local.is_new_session),
            handover,
        });
        let checks: Vec<_> = checks.collect();
        let mut change = Change::default();
        for check in &checks {
            let handover = check.handover.clone();
            match check.verdict {
                DeliveryVerdict::Received if self.cut_it_off(&local, &handover) => {
                    change.items.push(ItemChange::ComeBack {
                        handover,
                        is_doubtful: true,
                    });
                    local.is_new_session = false;
                }
                DeliveryVerdict::Received => {
                    if self.handed.contains(&handover) {
                        let withdrawn = self.withdrawn(&mut local, &handover, &check.items);
                        change.events.extend(withdrawn);
                        change.events.extend(delivered_event(&check.items));
                        change
                            .events
                            .extend(self.sets_or_resumes_goals(&check.items));
                        change.items.push(ItemChange::Heard(handover.clone()));
                    }
                    change.items.push(ItemChange::Sure(handover));
                    local.is_new_session = false;
                }
                DeliveryVerdict::NotReceived | DeliveryVerdict::Unknown => {
                    change.items.push(ItemChange::ComeBack {
                        handover,
                        is_doubtful: check.verdict == DeliveryVerdict::Unknown,
                    });
                }
            }
        }
        let is_sure = |check: &&HandoverCheck| check.verdict == DeliveryVerdict::NotReceived;
        for _ in checks
            .iter()
            .filter(is_sure)
            .filter(|check| super::events::are_all_events(&check.items))
        {
            local.event_wakes.wasnt_received();
        }
        local.just_heard.clear();
        let begins_again = self.resets_or_restarts_turn(&mut local, &checks, &mut change);
        if local.hold.is_stopping() {
            change.items.push(ItemChange::WithdrawAll(GO_ON));
        } else {
            self.deduplicate_resume_items(&checks, begins_again, &mut change);
        }
        change.local = Some(local);
        self.happened(change);
        if !self.needs_session_probe() {
            self.look_soon(false);
        }
    }

    fn resets_or_restarts_turn(
        &self,
        local: &mut Local,
        checks: &[HandoverCheck],
        change: &mut Change,
    ) -> bool {
        if local.is_new_session {
            local.leave_session();
            change.items.push(ItemChange::WithdrawAll(PAST));
            return true;
        }
        let began = checks
            .iter()
            .find(|check| local.began_with.as_ref() == Some(&check.handover));
        began.is_some_and(|check| check.verdict == DeliveryVerdict::NotReceived)
    }

    fn deduplicate_resume_items(
        &self,
        checks: &[HandoverCheck],
        begins_again: bool,
        change: &mut Change,
    ) {
        let go_ons = |items: Vec<Item>| {
            let its = items.into_iter().filter(Item::goes_on);
            its.map(|item| item.id).collect::<Vec<_>>()
        };
        let newer = go_ons(self.waiting_items());
        let back = checks.iter().filter(|check| check.receipt_unconfirmed());
        let back = go_ons(back.flat_map(|check| check.items.clone()).collect());
        if begins_again {
            change.items.push(ItemChange::Withdraw(newer));
        } else if !newer.is_empty() {
            change.items.push(ItemChange::Withdraw(back));
        }
    }

    pub(super) fn mark_handover_heard(&mut self, handover: String, is_saved: bool) {
        if !self.handed.contains(&handover) {
            return;
        }
        let told = self.told_in(&handover);
        let mut local = self.next_local();
        let mut change = Change::default();
        let withdrawn = self.withdrawn(&mut local, &handover, &told);
        change.events.extend(withdrawn);
        change.events.extend(delivered_event(&told));
        change.events.extend(self.sets_or_resumes_goals(&told));
        change.items.push(ItemChange::Heard(handover.clone()));
        let is_the_turns_own = local.began_with.as_ref() == Some(&handover);
        let interrupt = local.interrupt.as_mut().filter(|_| !is_the_turns_own);
        let is_sure = interrupt.is_none();
        if let Some(interrupt) = interrupt {
            interrupt.may_cut_off(&handover);
        }
        if is_saved {
            change
                .items
                .extend(is_sure.then_some(ItemChange::Sure(handover)));
            local.is_new_session = false;
        } else {
            local.just_heard.push(handover);
        }
        change.local = Some(local);
        self.happened(change);
        self.look_soon(false);
    }

    pub(super) fn handle_handover_dropped(&mut self, handover: String) {
        if !self.handed.contains(&handover) {
            return;
        }
        let mut local = self.next_local();
        if local.began_with.as_ref() == Some(&handover)
            && !local.hold.is_stopping()
            && local.interrupt.is_none()
            && !self.is_paused_or_signed_out()
        {
            local.hold.set(WaitsForYou::Failed);
        }
        self.happened(Change {
            items: vec![ItemChange::ComeBack {
                is_doubtful: !may_be_in_a_session(&handover),
                handover,
            }],
            local: Some(local),
            ..Change::default()
        });
        if !self.summary.as_stored().running {
            self.look_soon(false);
        }
    }

    pub(super) fn confirm_heard_handovers(&self, local: &mut Local) -> Change {
        let heard = std::mem::take(&mut local.just_heard);
        local.is_new_session &= heard.is_empty();
        let interrupt = local.interrupt.as_ref();
        let may_be_cut_off = |it: &String| interrupt.is_some_and(|its| its.may_have_cut_off(it));
        let heard = heard.into_iter().filter(|it| !may_be_cut_off(it));
        Change {
            items: heard.map(ItemChange::Sure).collect(),
            ..Change::default()
        }
    }

    pub(super) fn mark_answers_heard(&self) -> Change {
        let handed = self.handed.iter();
        let answers = handed.filter(|handover| !may_be_in_a_session(handover));
        Change {
            items: answers.cloned().map(ItemChange::Heard).collect(),
            ..Change::default()
        }
    }

    pub(super) fn discard_empty_new_session(&mut self, local: &mut Local) -> Change {
        if !local.is_new_session
            || !local.just_heard.is_empty()
            || self.first_unread_handover().is_some()
        {
            return Change::default();
        }
        local.leave_session();
        self.process.leave();
        let mut change = self.clear_background_work(None);
        change.items.push(ItemChange::WithdrawAll(PAST));
        change
    }
}

pub(super) async fn await_probe(probe: &mut Option<SessionProbe>) -> ProbeResult {
    match probe {
        Some(probe) => (&mut probe.result).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_verdict_depends_on_session_probe_result() {
        let has = |handovers: &[&str], would_show_the_rest| {
            Ok(Known::Has {
                handovers: handovers.iter().map(|it| (*it).to_owned()).collect(),
                would_show_the_rest,
            })
        };
        let no_answer = Err("it hangs".to_owned());
        for (result, in_a_new_one, in_an_old_one) in [
            (
                has(&["a-1"], true),
                DeliveryVerdict::Received,
                DeliveryVerdict::Received,
            ),
            (
                has(&["a-1"], false),
                DeliveryVerdict::Received,
                DeliveryVerdict::Received,
            ),
            (
                has(&[], true),
                DeliveryVerdict::NotReceived,
                DeliveryVerdict::NotReceived,
            ),
            (
                has(&[], false),
                DeliveryVerdict::Unknown,
                DeliveryVerdict::Unknown,
            ),
            (
                Ok(Known::NoSession),
                DeliveryVerdict::NotReceived,
                DeliveryVerdict::Unknown,
            ),
            (
                no_answer,
                DeliveryVerdict::Unknown,
                DeliveryVerdict::Unknown,
            ),
        ] {
            assert_eq!(
                delivery_verdict("a-1", &result, true),
                in_a_new_one,
                "{result:?}"
            );
            assert_eq!(
                delivery_verdict("a-1", &result, false),
                in_an_old_one,
                "{result:?}"
            );
        }
        let of_an_older_meh = delivery_verdict("01j", &has(&[], true), false);
        assert_eq!(of_an_older_meh, DeliveryVerdict::Unknown);
    }
}
