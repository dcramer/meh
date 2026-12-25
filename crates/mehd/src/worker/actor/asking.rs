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
        self.process.is_gone() && self.was_told()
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

    pub(super) fn ask_its_session(&mut self) {
        let mut handovers = self.handed.clone();
        handovers.extend(self.local.just_heard.clone());
        let mut asked = handovers.clone();
        asked.retain(|handover| may_be_in_a_session(handover));
        let session = self.local.session.clone().filter(|_| !asked.is_empty());
        let Some(session) = session else {
            let nothing_to_ask = Err("it has no session".to_owned());
            return self.its_session_said(handovers, &nothing_to_ask);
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
        let answer = Box::pin(async move {
            is_left.await;
            catalog.ask(&asks).await
        });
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
        let doubts = handovers.into_iter().map(|handover| Doubt {
            items: self.told_in(&handover),
            verdict: verdict(&handover, answer, local.is_new_session),
            handover,
        });
        let doubts: Vec<_> = doubts.collect();
        let mut change = Change::default();
        for doubt in &doubts {
            let handover = doubt.handover.clone();
            match doubt.verdict {
                Verdict::HasIt if self.cut_it_off(&local, &handover) => {
                    change.items.push(ItemChange::ComeBack {
                        handover,
                        is_doubtful: true,
                    });
                    local.is_new_session = false;
                }
                Verdict::HasIt => {
                    if self.handed.contains(&handover) {
                        let withdrawn = self.withdrawn(&mut local, &handover, &doubt.items);
                        change.events.extend(withdrawn);
                        change.events.extend(delivered(&doubt.items));
                        change
                            .events
                            .extend(self.sets_or_resumes_goals(&doubt.items));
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
        local.just_heard.clear();
        let begins_again = self.leaves_or_begins_again(&mut local, &doubts, &mut change);
        if local.hold.is_stopping() {
            change.items.push(ItemChange::WithdrawAll(GO_ON));
        } else {
            self.keep_one_go_on(&doubts, begins_again, &mut change);
        }
        change.local = Some(local);
        self.happened(change);
        if !self.is_in_doubt() {
            self.look_soon(false);
        }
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

    pub(super) fn heard(&mut self, handover: String, is_saved: bool) {
        if !self.handed.contains(&handover) {
            return;
        }
        let told = self.told_in(&handover);
        let mut local = self.next_local();
        let mut change = Change::default();
        let withdrawn = self.withdrawn(&mut local, &handover, &told);
        change.events.extend(withdrawn);
        change.events.extend(delivered(&told));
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

    pub(super) fn dropped(&mut self, handover: String) {
        if !self.handed.contains(&handover) {
            return;
        }
        let mut local = self.next_local();
        if local.began_with.as_ref() == Some(&handover)
            && !local.hold.is_stopping()
            && local.interrupt.is_none()
            && !self.is_put_off()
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

    pub(super) fn is_sure(&self, local: &mut Local) -> Change {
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

    pub(super) fn its_answers_are_heard(&self) -> Change {
        let handed = self.handed.iter();
        let answers = handed.filter(|handover| !may_be_in_a_session(handover));
        Change {
            items: answers.cloned().map(ItemChange::Heard).collect(),
            ..Change::default()
        }
    }

    pub(super) fn leaves_a_session_that_heard_nothing(&mut self, local: &mut Local) -> Change {
        if !local.is_new_session || !local.just_heard.is_empty() || self.unread().is_some() {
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
