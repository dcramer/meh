use super::{Actor, handing::Going, words::withdrawn};
use crate::store::{Change, Local, inbox::Item};
use meh_proto::{
    event::{EventKind, Offer},
    id::QuestionId,
};
use meh_thread::{Question, Thread, What, Withdraws, hears_a_person_next, may_show_its_question};

pub(super) struct Unanswered {
    pub id: QuestionId,
    pub text: String,
    pub offer: Option<Offer>,
    pub was_shown: bool,
}

impl From<Question> for Unanswered {
    fn from(question: Question) -> Self {
        Self {
            id: question.id,
            text: question.text,
            offer: question.offer,
            was_shown: false,
        }
    }
}

fn has_a_persons_message(items: &[Item]) -> bool {
    let mut whats = items.iter().map(|item| item.what(&[]));
    whats.any(What::is_a_persons_message)
}

impl Actor {
    pub(super) fn is_asking(&self) -> bool {
        let local = self.next_local();
        let is_unseen = local.asks.is_some() || local.unshown.is_some();
        is_unseen || self.summary.question.is_some() && !self.outlived
    }

    pub(super) fn asks(&self, local: &mut Local, question: Question) -> Option<EventKind> {
        if !self.is_running() {
            return Some(question.asked());
        }
        local.asks = Some(match local.asks.take() {
            Some(before) => before.and(question),
            None => question,
        });
        None
    }

    pub(super) fn shows_or_holds_back(
        &self,
        local: &mut Local,
        question: Option<Question>,
    ) -> Option<Question> {
        let question = question?;
        if !hears_a_person_next(&self.known(&self.waiting(), local, false)) {
            return Some(question);
        }
        local.unshown = Some(question);
        None
    }

    pub(super) fn shows_what_it_held_back(&mut self, thread: &Thread) -> bool {
        if self.is_running() || !may_show_its_question(thread) {
            return false;
        }
        let mut local = self.next_local();
        let Some(question) = local.unshown.take() else {
            return false;
        };
        self.happened(Change {
            events: vec![question.asked()],
            local: Some(local),
            ..Change::default()
        });
        true
    }

    fn unanswered(&self, local: &Local) -> Vec<Unanswered> {
        let shown = self.summary.question.filter(|id| self.native != Some(*id));
        let shown = shown.map(|id| {
            let (text, offer) = self.shared.asked(self.thread).unwrap_or_default();
            Unanswered {
                id,
                text,
                offer,
                was_shown: true,
            }
        });
        let unseen = [&local.unshown, &local.asks].into_iter().flatten().cloned();
        shown.into_iter().chain(unseen.map(Into::into)).collect()
    }

    fn withdrawn_by(&self, going: &Going) -> Vec<Unanswered> {
        if !has_a_persons_message(going.said()) {
            return vec![];
        }
        self.unanswered(&self.next_local())
    }

    pub(super) fn would_withdraw(&self, going: &Going, handover: &str) -> Option<Withdraws> {
        let questions: Vec<_> = self.withdrawn_by(going).iter().map(|it| it.id).collect();
        (!questions.is_empty()).then(|| Withdraws {
            handover: handover.to_owned(),
            questions,
        })
    }

    pub(super) fn says_whats_withdrawn(&self, going: &Going) -> Vec<String> {
        self.withdrawn_by(going).iter().map(withdrawn).collect()
    }

    pub(super) fn withdrawn(
        &self,
        local: &mut Local,
        handover: &str,
        heard: &[Item],
    ) -> Vec<EventKind> {
        let its = |withdraws: &mut Withdraws| withdraws.handover == handover;
        let Some(withdraws) = local.withdraws.take_if(its) else {
            return vec![];
        };
        if !has_a_persons_message(heard) {
            return vec![];
        }
        let is_withdrawn = |id: QuestionId| withdraws.questions.contains(&id);
        let events = self.unanswered(local).into_iter();
        let events = events.filter(|its| is_withdrawn(its.id));
        let events = events.map(|its| EventKind::QuestionWithdrawn {
            id: its.id,
            question: its.text,
        });
        let events = events.collect();
        local.asks.take_if(|its| is_withdrawn(its.id));
        local.unshown.take_if(|its| is_withdrawn(its.id));
        events
    }

    pub(super) fn what_is_open(&self, going: &Going) -> Option<String> {
        if !self.withdrawn_by(going).is_empty() {
            return None;
        }
        let local = self.next_local();
        if let Some(question) = local.asks.or(local.unshown) {
            return Some(format!(
                "You already asked \"{}\". The person sees it once your turn ends, and the answer \
                 comes as a message, so don't ask it again.",
                question.text
            ));
        }
        self.summary.question?;
        let (asked, _) = self.shared.asked(self.thread).unwrap_or_default();
        Some(format!(
            "Your question \"{asked}\" is still open. The answer comes as a message, so don't ask \
             it again."
        ))
    }
}
