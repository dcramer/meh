use meh_proto::{
    event::{EventKind, Offer},
    id::{QuestionId, SecretRequestId},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Question {
    pub id: QuestionId,
    pub text: String,
    pub choices: Vec<String>,
    pub pick: Option<usize>,
    pub offer: Option<Offer>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Withdraws {
    pub handover: String,
    pub questions: Vec<QuestionId>,
    #[serde(default)]
    pub secrets: Vec<SecretRequestId>,
}

impl Question {
    pub fn and(self, next: Self) -> Self {
        Self {
            id: self.id,
            text: [self.written_out(), next.written_out()].join("\n\n"),
            choices: vec![],
            pick: None,
            offer: None,
        }
    }

    pub fn asked(self) -> EventKind {
        EventKind::Asked {
            id: self.id,
            question: self.text,
            choices: self.choices,
            pick: self.pick,
            blocks: false,
            offer: self.offer,
        }
    }

    fn written_out(self) -> String {
        if self.choices.is_empty() {
            return self.text;
        }
        let choices = self.choices.iter().map(|choice| format!("- {choice}"));
        let choices = choices.collect::<Vec<_>>().join("\n");
        format!("{}\n\n{choices}", self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_questions_become_one_that_says_both() {
        let question = |at, text: &str, choices: &[&str]| Question {
            id: QuestionId::made_at(at),
            text: text.to_owned(),
            choices: choices.iter().map(|it| (*it).to_owned()).collect(),
            pick: (!choices.is_empty()).then_some(0),
            offer: None,
        };
        let which = question(1, "Which branch?", &["main", "dev"]);
        let both = which.clone().and(question(2, "What name?", &[]));
        let text = "Which branch?\n\n- main\n- dev\n\nWhat name?".to_owned();
        assert_eq!(
            both,
            Question {
                text,
                choices: vec![],
                pick: None,
                ..which
            }
        );
    }
}
