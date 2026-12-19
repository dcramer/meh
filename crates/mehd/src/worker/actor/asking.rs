use super::{Actor, handing::delivered};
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

pub(in crate::worker) const SHOULD_HAVE_READ_IT_WITHIN: Duration = Duration::from_secs(30);

const NEVER_READ_IT: &str = "The agent never read what it was told";

pub(super) type Answer = Result<Known, String>;

pub(super) struct Asking {
    handovers: Vec<String>,
    answer: Pin<Box<dyn Future<Output = Answer> + Send>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    HasIt,
    HasntGotIt,
    CantSay,
}

fn verdict(handover: &str, answer: &Answer, is_new_session: bool) -> Verdict {
    match answer {
        _ if !may_be_in_a_session(handover) => Verdict::CantSay,
        Err(_) => Verdict::CantSay,
        Ok(Known::NoSession) if is_new_session => Verdict::HasntGotIt,
        Ok(Known::NoSession) => Verdict::CantSay,
        Ok(Known::Has { handovers, .. }) if handovers.iter().any(|it| it == handover) => {
            Verdict::HasIt
        }
        Ok(Known::Has {
            would_show_the_rest: true,
            ..
        }) => Verdict::HasntGotIt,
        Ok(Known::Has { .. }) => Verdict::CantSay,
    }
}

struct Doubt {
    handover: String,
    items: Vec<Item>,
    verdict: Verdict,
}

impl Doubt {
    fn is_back(&self) -> bool {
        self.verdict != Verdict::HasIt
    }
}

impl Actor {
    pub(super) fn is_in_doubt(&self) -> bool {
        self.process.is_gone()
            && (!self.handed.is_empty() || self.next_local().just_heard.is_some())
    }

    pub(super) fn stops_what_is_in_doubt(&mut self) {
        self.is_stopped = !self.handed.is_empty() || self.next_local().just_heard.is_some();
    }

    pub(super) fn unread(&self) -> Option<&String> {
        self.handed
            .iter()
            .find(|handover| may_be_in_a_session(handover))
    }

    pub(super) fn when_it_should_have_read_it(&mut self) -> Option<Instant> {
        let is_idle = self.process.is_running() && !self.summary.as_stored().running;
        let is_unread = is_idle && self.unread().is_some();
        let from_now = || Instant::now() + SHOULD_HAVE_READ_IT_WITHIN;
        let at = self.should_have_read_it_at.unwrap_or_else(from_now);
        self.should_have_read_it_at = is_unread.then_some(at);
        self.should_have_read_it_at
    }

    pub(super) fn leave_what_reads_nothing(&mut self) {
        self.should_have_read_it_at = None;
        tracing::warn!(
            "gen_ai.conversation.id" = %self.thread,
            "an agent never said that it read what it was told, so its session is asked"
        );
        self.was_cut_off(CutOff::Agent, Some(NEVER_READ_IT.to_owned()));
        self.look_soon(false);
    }

    pub(super) fn ask_if_in_doubt(&mut self) {
        let is_behind = self.unsaved.is_some() || self.out_of_room;
        if self.asking.is_some() || self.is_quitting || is_behind || !self.is_in_doubt() {
            return;
        }
        let mut handovers = self.handed.clone();
        handovers.extend(self.local.just_heard.clone());
        let mut asked = handovers.clone();
        asked.retain(|handover| may_be_in_a_session(handover));
        let session = self.local.session.clone().filter(|_| !asked.is_empty());
        let Some(session) = session else {
            let nothing_to_ask = Err("it has no session".to_owned());
            return self.its_session_said(handovers, &nothing_to_ask);
        };
        if !self.account_is_ready() {
            return;
        }
        let launcher = self.shared.launcher.clone();
        let is_signed_out = !launcher.is_ready(self.summary.profile);
        if is_signed_out {
            let is_put_off = self.is_put_off() || self.summary.archived.is_some();
            let is_held = self.local.waits_for_you.is_some();
            if !is_put_off && !is_held {
                self.start_unheard();
            }
            return;
        }
        let store = &self.shared.store;
        let last_known = store.with(|store| store.last_heard(self.thread, &handovers));
        let asks = Asks {
            thread: self.thread,
            profile: self.summary.profile,
            session,
            handovers: asked,
            last_known: last_known.unwrap_or_default(),
        };
        let answer = Box::pin(async move { launcher.ask(&asks).await });
        self.asking = Some(Asking { handovers, answer });
    }

    pub(super) fn answered(&mut self, answer: &Answer) {
        let Some(asking) = self.asking.take() else {
            return;
        };
        match answer {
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
        self.its_session_said(asking.handovers, answer);
    }

    fn its_session_said(&mut self, handovers: Vec<String>, answer: &Answer) {
        let mut local = self.next_local();
        let store = &self.shared.store;
        let doubts = handovers.into_iter().map(|handover| {
            let items = store.with(|store| store.told_in(self.thread, &handover));
            Doubt {
                items: items.unwrap_or_default(),
                verdict: verdict(&handover, answer, local.is_new_session),
                handover,
            }
        });
        let doubts: Vec<_> = doubts.collect();
        let mut change = Change::default();
        for doubt in &doubts {
            let handover = doubt.handover.clone();
            match doubt.verdict {
                Verdict::HasIt => {
                    if self.handed.contains(&handover) {
                        change.events.extend(delivered(&doubt.items));
                        change.items.push(ItemChange::Heard(handover.clone()));
                    }
                    change.items.push(ItemChange::Sure(handover));
                    local.is_new_session = false;
                }
                Verdict::HasntGotIt | Verdict::CantSay => {
                    change.items.push(ItemChange::ComeBack {
                        handover,
                        is_doubtful: doubt.verdict == Verdict::CantSay,
                    });
                }
            }
        }
        local.just_heard = None;
        let begins_again = self.leaves_or_begins_again(&mut local, &doubts, &mut change);
        self.keep_one_go_on(&doubts, begins_again, &mut change);
        if std::mem::take(&mut self.is_stopped) {
            self.whats_new_goes_next(&mut local, &doubts);
        }
        change.local = Some(local);
        self.happened(change);
        self.look_soon(false);
    }

    fn leaves_or_begins_again(
        &self,
        local: &mut Local,
        doubts: &[Doubt],
        change: &mut Change,
    ) -> bool {
        if local.is_new_session {
            local.leave_session();
            change.items.push(ItemChange::WithdrawAll(PAST));
            return true;
        }
        let began = doubts
            .iter()
            .find(|doubt| local.began_with.as_ref() == Some(&doubt.handover));
        began.is_some_and(|doubt| doubt.verdict == Verdict::HasntGotIt)
    }

    fn keep_one_go_on(&self, doubts: &[Doubt], begins_again: bool, change: &mut Change) {
        if self.is_stopped {
            change.items.push(ItemChange::WithdrawAll(GO_ON));
            return;
        }
        let go_ons = |items: Vec<Item>| {
            let its = items.into_iter().filter(Item::goes_on);
            its.map(|item| item.id).collect::<Vec<_>>()
        };
        let newer = go_ons(self.waiting_items());
        let back = doubts.iter().filter(|doubt| doubt.is_back());
        let back = go_ons(back.flat_map(|doubt| doubt.items.clone()).collect());
        if begins_again {
            change.items.push(ItemChange::Withdraw(newer));
        } else if !newer.is_empty() {
            change.items.push(ItemChange::Withdraw(back));
        }
    }

    fn whats_new_goes_next(&self, local: &mut Local, doubts: &[Doubt]) {
        self.has_stopped(local);
        let is_later = |doubt: &&Doubt| {
            let did_begin_it = local.began_with.as_ref() == Some(&doubt.handover);
            doubt.is_back() && !did_begin_it && self.unread() == Some(&doubt.handover)
        };
        let mut later = doubts.iter().filter(is_later);
        let is_archived = local.waits_for_you == Some(WaitsForYou::Archived);
        if !is_archived && later.any(|doubt| doubt.items.iter().any(Item::is_from_a_person)) {
            local.waits_for_you = None;
        }
    }

    pub(super) fn heard(&mut self, handover: String, is_saved: bool) {
        if !self.handed.contains(&handover) {
            return;
        }
        let store = &self.shared.store;
        let told = store.with(|store| store.told_in(self.thread, &handover));
        let mut local = self.next_local();
        let mut change = self.is_sure(&mut local);
        change.events.extend(delivered(&told.unwrap_or_default()));
        change.items.push(ItemChange::Heard(handover.clone()));
        if is_saved {
            change.items.push(ItemChange::Sure(handover));
            local.is_new_session = false;
        } else {
            local.just_heard = Some(handover);
        }
        change.local = Some(local);
        self.happened(change);
        self.look_soon(false);
    }

    pub(super) fn dropped(&mut self, handover: String) {
        if !self.handed.contains(&handover) {
            return;
        }
        let mut local = self.next_local();
        if local.began_with.as_ref() == Some(&handover) {
            let store = &self.shared.store;
            let told = store.with(|store| store.told_in(self.thread, &handover));
            let told = told.unwrap_or_default().into_iter();
            self.began_for = told.map(|item| item.id).collect();
            local.hold(WaitsForYou::Failed);
        }
        self.happened(Change {
            items: vec![ItemChange::ComeBack {
                handover,
                is_doubtful: false,
            }],
            local: Some(local),
            ..Change::default()
        });
    }

    pub(super) fn is_sure(&self, local: &mut Local) -> Change {
        let heard = local.just_heard.take();
        local.is_new_session &= heard.is_none();
        let handed = self.handed.iter();
        let answers = handed.filter(|handover| !may_be_in_a_session(handover));
        let answers = answers.map(|handover| ItemChange::Heard(handover.clone()));
        Change {
            items: heard
                .map(ItemChange::Sure)
                .into_iter()
                .chain(answers)
                .collect(),
            ..Change::default()
        }
    }

    pub(super) fn leaves_a_session_that_heard_nothing(&mut self, local: &mut Local) -> Change {
        if !local.is_new_session || local.just_heard.is_some() || self.unread().is_some() {
            return Change::default();
        }
        local.leave_session();
        self.process.leave();
        let mut change = self.what_it_leaves(None);
        change.items.push(ItemChange::WithdrawAll(PAST));
        change
    }
}

pub(super) async fn its_answer(asking: &mut Option<Asking>) -> Answer {
    match asking {
        Some(asking) => (&mut asking.answer).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whether_its_told_again_depends_on_what_its_session_says() {
        let has = |handovers: &[&str], would_show_the_rest| {
            Ok(Known::Has {
                handovers: handovers.iter().map(|it| (*it).to_owned()).collect(),
                would_show_the_rest,
            })
        };
        let no_answer = Err("it hangs".to_owned());
        for (answer, in_a_new_one, in_an_old_one) in [
            (has(&["a-1"], true), Verdict::HasIt, Verdict::HasIt),
            (has(&["a-1"], false), Verdict::HasIt, Verdict::HasIt),
            (has(&[], true), Verdict::HasntGotIt, Verdict::HasntGotIt),
            (has(&[], false), Verdict::CantSay, Verdict::CantSay),
            (Ok(Known::NoSession), Verdict::HasntGotIt, Verdict::CantSay),
            (no_answer, Verdict::CantSay, Verdict::CantSay),
        ] {
            assert_eq!(verdict("a-1", &answer, true), in_a_new_one, "{answer:?}");
            assert_eq!(verdict("a-1", &answer, false), in_an_old_one, "{answer:?}");
        }
        let of_an_older_meh = verdict("01j", &has(&[], true), false);
        assert_eq!(of_an_older_meh, Verdict::CantSay);
    }
}
