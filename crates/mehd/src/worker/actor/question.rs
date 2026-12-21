use super::Actor;
use crate::store::Local;
use meh_proto::event::EventKind;
use meh_thread::Question;

impl Actor {
    pub(super) fn is_asking(&self) -> bool {
        self.next_local().asks.is_some() || self.summary.question.is_some() && !self.outlived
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

    pub(super) fn what_is_open(&self) -> Option<String> {
        if let Some(question) = self.next_local().asks {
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
