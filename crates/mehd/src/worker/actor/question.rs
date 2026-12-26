use super::{
    Actor, Result, WorkerError,
    handing::Going,
    words::{dismissed, withdrawn},
};
use crate::store::{
    Change, Local,
    inbox::{Body, Id, Item, ItemChange, NewItem},
};
use crate::{runner::NotSent, thread_validation::ThreadValidationError};
use meh_proto::{
    event::{EventKind, Offer, SecretRequest},
    id::QuestionId,
};
use meh_thread::{
    Question, Thread, TooLate, What, Withdraws, hears_a_person_next, may_show_its_question,
};

pub(super) enum Open {
    Question {
        id: QuestionId,
        text: String,
        offer: Option<Offer>,
    },
    Secret(SecretRequest),
}

impl From<Question> for Open {
    fn from(question: Question) -> Self {
        Self::Question {
            id: question.id,
            text: question.text,
            offer: question.offer,
        }
    }
}

impl Open {
    fn is_in(&self, withdraws: &Withdraws) -> bool {
        match self {
            Self::Question { id, .. } => withdraws.questions.contains(id),
            Self::Secret(its) => withdraws.secrets.contains(&its.id),
        }
    }

    fn withdrawn(self) -> EventKind {
        match self {
            Self::Question { id, text, .. } => EventKind::QuestionWithdrawn {
                id,
                question: text,
                dismissed: false,
            },
            Self::Secret(SecretRequest { id, name, .. }) => EventKind::SecretWithdrawn { id, name },
        }
    }
}

pub(super) struct Unanswered {
    pub open: Open,
    pub was_shown: bool,
}

fn asked(question: Option<Question>, secret: Option<SecretRequest>) -> Vec<EventKind> {
    let question = question.map(Question::asked).into_iter();
    question.chain(secret.map(EventKind::SecretAsked)).collect()
}

fn has_a_persons_message(items: &[Item]) -> bool {
    let mut whats = items.iter().map(|item| item.what(&[]));
    whats.any(What::is_a_persons_message)
}

impl Actor {
    pub(super) fn is_asking(&self) -> bool {
        let local = self.next_local();
        let is_unseen = local.asks.is_some()
            || local.unshown.is_some()
            || local.needs_secret.is_some()
            || local.unshown_secret.is_some();
        is_unseen || self.summary.asks_something() && !self.outlived
    }

    pub(super) fn may_ask(&self) -> Result<()> {
        match self.summary.archived {
            Some(_) => Err(ThreadValidationError::TooLate(TooLate::Archived).into()),
            None if self.is_asking() => Err(WorkerError::AlreadyAsking),
            None => Ok(()),
        }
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
        secret: Option<SecretRequest>,
    ) -> Vec<EventKind> {
        let asks = question.is_some() || secret.is_some();
        if asks && hears_a_person_next(&self.known(&self.waiting(), local, false)) {
            local.unshown = question.or(local.unshown.take());
            local.unshown_secret = secret.or(local.unshown_secret.take());
            return vec![];
        }
        asked(question, secret)
    }

    pub(super) fn shows_what_it_held_back(&mut self, thread: &Thread) -> bool {
        if self.is_running() || !may_show_its_question(thread) {
            return false;
        }
        let mut local = self.next_local();
        let events = asked(local.unshown.take(), local.unshown_secret.take());
        if events.is_empty() {
            return false;
        }
        self.happened(Change {
            events,
            local: Some(local),
            ..Change::default()
        });
        true
    }

    fn unanswered(&self, local: &Local) -> Vec<Unanswered> {
        let shown = self.summary.question.filter(|id| self.native != Some(*id));
        let shown = shown.map(|id| {
            let (text, offer) = self.shared.asked(self.thread).unwrap_or_default();
            Open::Question { id, text, offer }
        });
        let shown = shown.into_iter();
        let shown = shown.chain(self.summary.secret.clone().map(Open::Secret));
        let questions = [&local.unshown, &local.asks].into_iter().flatten();
        let secrets = [&local.unshown_secret, &local.needs_secret].into_iter();
        let unseen = questions.cloned().map(Open::from);
        let unseen = unseen.chain(secrets.flatten().cloned().map(Open::Secret));
        let is = |was_shown| move |open| Unanswered { open, was_shown };
        shown.map(is(true)).chain(unseen.map(is(false))).collect()
    }

    fn withdrawn_by(&self, going: &Going) -> Vec<Unanswered> {
        if !has_a_persons_message(going.said()) {
            return vec![];
        }
        self.unanswered(&self.next_local())
    }

    pub(super) fn would_withdraw(&self, going: &Going, handover: &str) -> Option<Withdraws> {
        let mut withdraws = Withdraws {
            handover: handover.to_owned(),
            ..Withdraws::default()
        };
        let all = self.withdrawn_by(going);
        for its in &all {
            match &its.open {
                Open::Question { id, .. } => withdraws.questions.push(*id),
                Open::Secret(its) => withdraws.secrets.push(its.id),
            }
        }
        (!all.is_empty()).then_some(withdraws)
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
        let events = self.unanswered(local).into_iter().map(|its| its.open);
        let events = events.filter(|open| open.is_in(&withdraws));
        let events = events.map(Open::withdrawn).collect();
        for question in [&mut local.asks, &mut local.unshown] {
            question.take_if(|its| withdraws.questions.contains(&its.id));
        }
        for secret in [&mut local.needs_secret, &mut local.unshown_secret] {
            secret.take_if(|its| withdraws.secrets.contains(&its.id));
        }
        events
    }

    pub(super) fn holds_its_turn(&self, question: QuestionId) -> bool {
        self.native == Some(question) && !self.outlived && self.process.is_running()
    }

    pub(super) async fn answers_in_its_turn(
        &mut self,
        question: QuestionId,
        answer: &str,
        id: String,
        mut change: Change,
    ) -> Result<()> {
        change.items.push(ItemChange::Hand {
            ids: vec![id],
            handover: question.to_string(),
        });
        self.commit(change)?;
        self.passes_on_the_answer(question, answer).await;
        Ok(())
    }

    pub(super) async fn passes_on_the_answer(&mut self, question: QuestionId, answer: &str) {
        let Some(session) = self.process.session() else {
            return;
        };
        let answered = session.answer(question, answer).await;
        self.native = None;
        match answered {
            Ok(()) => {}
            Err(NotSent::Unsure) => tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                question = %question,
                "an agent didn't say if it got an answer"
            ),
            Err(error) => self.refused_an_answer(question, &error.to_string()),
        }
    }

    pub(super) fn refused_an_answer(&mut self, question: QuestionId, why: &str) {
        tracing::warn!(
            "gen_ai.conversation.id" = %self.thread,
            question = %question,
            "exception.message" = why,
            "an agent didn't take an answer"
        );
        let handover = question.to_string();
        if !self.handed.contains(&handover) {
            return;
        }
        self.happened(Change {
            items: vec![ItemChange::ComeBack {
                handover,
                is_doubtful: false,
            }],
            ..Change::default()
        });
    }

    pub(super) async fn dismiss(&mut self, question: QuestionId) -> Result<()> {
        if self.summary.question != Some(question) {
            return Ok(());
        }
        let (asked, offer) = self.shared.asked(self.thread)?;
        let text = dismissed(&asked, offer.as_ref());
        let id = format!("dismissed:{question}");
        let change = Change {
            events: vec![EventKind::QuestionWithdrawn {
                id: question,
                question: asked,
                dismissed: true,
            }],
            items: vec![ItemChange::Put {
                item: NewItem {
                    id: Id::Is(id.clone()),
                    body: Body::Note {
                        text: text.clone(),
                        answers: vec![],
                    },
                    starts: false,
                },
                shown_by: Some(0),
            }],
            ..Change::default()
        };
        match self.holds_its_turn(question) {
            true => self.answers_in_its_turn(question, &text, id, change).await,
            false => self.commit(change),
        }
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
        let unseen = local.needs_secret.or(local.unshown_secret);
        if let Some(secret) = unseen.as_ref().or(self.summary.secret.as_ref()) {
            return Some(format!(
                "You already asked the person for {}. You hear of it in a message, so don't ask \
                 again.",
                secret.name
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
