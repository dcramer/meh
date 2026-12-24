use meh_client::{
    board::Board,
    drafts::{Of, Wrote},
};
use meh_link::api::threads::AnswerQuestion;
use meh_proto::id::{QuestionId, ThreadId};
use std::collections::BTreeMap;

pub struct FromOutside {
    pub id: Option<u64>,
    pub thread: ThreadId,
    pub question: Option<QuestionId>,
    pub text: String,
}

#[derive(Default)]
pub struct Outside {
    early: Vec<FromOutside>,
    going: BTreeMap<QuestionId, u64>,
}

impl Outside {
    pub fn waits(&mut self, answer: FromOutside) {
        self.early.push(answer);
    }

    pub fn waited(&mut self) -> Vec<FromOutside> {
        std::mem::take(&mut self.early)
    }

    pub fn sends(
        &mut self,
        board: &mut Board,
        answer: &FromOutside,
        is_in_the_composer: bool,
    ) -> Result<(), &'static str> {
        let (thread, text) = (answer.thread, &answer.text);
        let listed = board.index.threads.get(&thread);
        let asks = listed.and_then(|it| it.summary.question);
        let question = answer.question.filter(|it| asks == Some(*it));
        let question =
            question.ok_or("Nothing is waiting for that answer, so it's in the composer")?;
        let asked = AnswerQuestion {
            thread,
            question,
            answer: text.clone(),
        };
        let typed = Wrote {
            text: text.clone(),
            of: is_in_the_composer.then_some(Of::Thread(thread)),
        };
        if !board.answer(asked, Some(typed)) {
            return Err("Another answer is on its way, so this one is in the composer");
        }
        self.going.extend(answer.id.map(|id| (question, id)));
        Ok(())
    }

    pub fn ended(&mut self, question: QuestionId) -> Option<u64> {
        self.going.remove(&question)
    }

    pub fn leaves(&mut self) -> impl Iterator<Item = Option<u64>> + use<> {
        self.going.clear();
        self.waited().into_iter().map(|its| its.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_goes_on_once_the_phone_leaves_its_gateway() {
        let (thread, question) = (ThreadId::made_at(1), QuestionId::made_at(1));
        let mut outside = Outside::default();
        outside.going.insert(question, 1);
        outside.waits(FromOutside {
            id: Some(2),
            thread,
            question: Some(question),
            text: "Yes".into(),
        });
        assert_eq!(outside.leaves().collect::<Vec<_>>(), [Some(2)]);
        assert_eq!(outside.ended(question), None);
        assert!(outside.waited().is_empty());
    }
}
