use crate::{Index, subthreads};
use meh_proto::id::ThreadId;

#[derive(Clone, Debug, PartialEq)]
pub enum FoldedLine {
    Asks(String),
    Draft(String),
    Prompt(String),
}

impl FoldedLine {
    pub fn of(
        index: &Index,
        thread: ThreadId,
        typed: &str,
        files: usize,
        prompt: String,
    ) -> Option<Self> {
        let listed = index.threads.get(&thread)?;
        let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(
            if let Some(asked) = subthreads::asks(index, thread, listed) {
                Self::Asks(asked)
            } else if !typed.is_empty() {
                Self::Draft(typed)
            } else if files > 0 {
                Self::Draft(match files {
                    1 => "1 file attached".to_owned(),
                    _ => format!("{files} files attached"),
                })
            } else {
                Self::Prompt(prompt)
            },
        )
    }

    pub fn words(&self) -> &str {
        match self {
            Self::Asks(words) | Self::Draft(words) | Self::Prompt(words) => words,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::id::QuestionId;

    #[test]
    fn a_question_comes_before_a_draft_and_a_draft_before_the_prompt() {
        let mut bench = Bench::new();
        let asks = bench.thread("asks", |summary| {
            (summary.question, summary.said) =
                (Some(QuestionId::made_at(1)), Some("Which one?".into()));
        });
        let quiet = bench.thread("quiet", |_| {});
        let line = |thread, typed: &str, files| {
            let prompt = "Reply to Claude".to_owned();
            FoldedLine::of(&bench.index, thread, typed, files, prompt).expect("a listed thread")
        };
        assert_eq!(line(asks, "So", 1), FoldedLine::Asks("Which one?".into()));
        assert_eq!(
            line(quiet, " First\n\n second ", 1),
            FoldedLine::Draft("First second".into())
        );
        assert_eq!(
            line(quiet, " ", 2),
            FoldedLine::Draft("2 files attached".into())
        );
        assert_eq!(
            line(quiet, "", 0),
            FoldedLine::Prompt("Reply to Claude".into())
        );
    }
}
