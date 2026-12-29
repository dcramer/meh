use super::Vocabulary;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptBuffer {
    at: Range<usize>,
    text: String,
    #[serde(default)]
    original: String,
    words: usize,
    yours_now: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub replace: Range<usize>,
    pub with: String,
}

impl TranscriptBuffer {
    pub fn over(selected: Range<usize>, field: &str) -> Self {
        let original = field.get(selected.clone()).unwrap_or_default().to_owned();
        Self {
            text: original.clone(),
            original,
            at: selected,
            words: 0,
            yours_now: 0,
        }
    }

    pub fn write(&mut self, said: &str, words: &Vocabulary, field: &str, cursor: usize) -> Edit {
        if said.trim().is_empty() {
            if self.words == 0 && self.text == self.original {
                let end = field.floor_char_boundary(self.at.end);
                return Edit {
                    replace: end..end,
                    with: String::new(),
                };
            }
            let Some(replace) = self.find(field) else {
                let at = field.floor_char_boundary(cursor);
                return Edit {
                    replace: at..at,
                    with: String::new(),
                };
            };
            let with = self.original.clone();
            self.at = replace.start..replace.start + with.len();
            self.text.clone_from(&with);
            self.words = 0;
            self.yours_now = 0;
            return Edit { replace, with };
        }
        let replace = self.find(field).unwrap_or_else(|| {
            self.yours_now = self.words;
            self.original.clear();
            cursor..cursor
        });
        self.words = said.split_whitespace().count();
        let with = match self.yours_now {
            0 => said.to_owned(),
            yours => {
                let rest: Vec<_> = said.split_whitespace().skip(yours).collect();
                rest.join(" ")
            }
        };
        let with = words.correct(&with);
        let with = between(&field[..replace.start], &with, &field[replace.end..]);
        self.at = replace.start..replace.start + with.len();
        self.text.clone_from(&with);
        Edit { replace, with }
    }

    fn find(&self, field: &str) -> Option<Range<usize>> {
        if field.get(self.at.clone()) == Some(&*self.text) {
            return Some(self.at.clone());
        }
        let mut found = field.match_indices(&*self.text);
        let (start, _) = found.next().filter(|_| !self.text.trim().is_empty())?;
        found
            .next()
            .is_none()
            .then(|| start..start + self.text.len())
    }
}

impl Edit {
    pub fn apply(&self, field: &str) -> String {
        let (before, after) = (&field[..self.replace.start], &field[self.replace.end..]);
        format!("{before}{}{after}", self.with)
    }

    pub fn moves(&self, selected: Range<usize>) -> Option<Range<usize>> {
        let end = self.replace.start + self.with.len();
        if selected.end < self.replace.start {
            return Some(selected);
        }
        (selected.start > self.replace.end).then(|| {
            let by = |at: usize| at - self.replace.end + end;
            by(selected.start)..by(selected.end)
        })
    }
}

fn between(before: &str, said: &str, after: &str) -> String {
    if said.is_empty() {
        return String::new();
    }
    let space = |is_needed| if is_needed { " " } else { "" };
    let opens = |c: char| c.is_whitespace() || "([{\"'/".contains(c);
    let closes = |c: char| c.is_whitespace() || ".,;:!?)]}\"'".contains(c);
    let left = space(before.chars().next_back().is_some_and(|c| !opens(c)));
    let right = space(after.chars().next().is_some_and(|c| !closes(c)));
    format!("{left}{said}{right}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(written: &mut TranscriptBuffer, field: &mut String, said: &str) {
        let edit = written.write(said, &Vocabulary::default(), field, field.len());
        *field = edit.apply(field);
    }

    #[test]
    fn what_you_say_grows_in_place_and_ends_as_the_better_text() {
        let mut field = "Look at , please".to_owned();
        let mut written = TranscriptBuffer::over(8..8, &field);
        for (said, now) in [
            ("the", "Look at the, please"),
            ("the side", "Look at the side, please"),
            ("The sidebar", "Look at The sidebar, please"),
        ] {
            say(&mut written, &mut field, said);
            assert_eq!(field, now);
        }
        say(&mut written, &mut field, "");
        assert_eq!(field, "Look at , please", "taken back");
    }

    #[test]
    fn it_keeps_a_space_from_what_is_beside_it() {
        for (field, at, now) in [
            ("", 0..0, "yes"),
            ("Well", 4..4, "Well yes"),
            ("Well\n", 5..5, "Well\nyes"),
            ("so", 0..0, "yes so"),
            ("(", 1..1, "(yes"),
            ("oh no", 3..5, "oh yes"),
            ("é!", 2..2, "é yes!"),
        ] {
            let mut said = field.to_owned();
            say(&mut TranscriptBuffer::over(at, field), &mut said, "yes");
            assert_eq!(said, now);
        }
    }

    #[test]
    fn you_can_type_elsewhere_while_you_talk() {
        let mut field = "First: ".to_owned();
        let mut written = TranscriptBuffer::over(7..7, &field);
        say(&mut written, &mut field, "one two");
        field.insert_str(0, "# ");
        say(&mut written, &mut field, "one two three");
        assert_eq!(field, "# First: one two three");
    }

    #[test]
    fn what_you_changed_stays_and_only_the_rest_is_added() {
        let mut field = String::new();
        let mut written = TranscriptBuffer::over(0..0, &field);
        say(&mut written, &mut field, "open tokyo now");
        field = field.replace("tokyo", "tokio");
        say(&mut written, &mut field, "Open Tokyo now, then test");
        assert_eq!(field, "open tokio now then test");
        say(&mut written, &mut field, "Open Tokyo now, then test it.");
        assert_eq!(field, "open tokio now then test it.");
    }

    #[test]
    fn what_is_replaced_by_fewer_words_is_not_skipped() {
        let mut state = meh_link::shared::State::default();
        let heard_as = ["get hub".to_owned()].into();
        let word = meh_link::shared::vocabulary::VocabularyEntry { heard_as };
        state.words.insert("GitHub".into(), word);
        let words = Vocabulary::of(&state);
        let mut field = String::new();
        let mut written = TranscriptBuffer::over(0..0, &field);
        for (said, now) in [
            ("ask get hub", "Ask GitHub"),
            ("ask get hub and get hub", "Ask GitHub and GitHub"),
        ] {
            let edit = written.write(said, &words, &field, field.len());
            field = edit.apply(&field).replacen("ask", "Ask", 1);
            assert_eq!(field, now);
        }
    }

    #[test]
    fn your_cursor_stays_where_you_are_typing() {
        let edit = Edit {
            replace: 5..8,
            with: "longer".into(),
        };
        assert_eq!(edit.moves(2..3), Some(2..3));
        assert_eq!(edit.moves(10..12), Some(13..15));
        assert_eq!(edit.moves(8..8), None, "it follows what you say");
        assert_eq!(edit.moves(5..5), None);
    }

    #[test]
    fn canceling_or_empty_transcript_keeps_selected_text() {
        let mut field = "Keep this".to_owned();
        let mut written = TranscriptBuffer::over(0..4, &field);
        say(&mut written, &mut field, "");
        assert_eq!(
            field, "Keep this",
            "empty before any speech leaves selection"
        );

        say(&mut written, &mut field, "um");
        assert_eq!(field, "um this");
        say(&mut written, &mut field, "");
        assert_eq!(field, "Keep this", "cancel restores original selected text");
    }

    #[test]
    fn empty_transcript_after_multibyte_edit_does_not_panic() {
        let mut field = "Hi".to_owned();
        let mut written = TranscriptBuffer::over(2..2, &field);
        say(&mut written, &mut field, "");
        field = "Hé".to_owned();
        say(&mut written, &mut field, "");
        assert_eq!(field, "Hé");
    }

    #[test]
    fn cancel_after_editing_dictated_text_does_not_reinsert_selection() {
        let mut field = "Keep".to_owned();
        let mut written = TranscriptBuffer::over(0..4, &field);
        say(&mut written, &mut field, "open tokyo now");
        assert_eq!(field, "open tokyo now");
        field = field.replace("tokyo", "tokio");
        say(&mut written, &mut field, "open tokyo now, then test");
        assert_eq!(field, "open tokio now then test");
        say(&mut written, &mut field, "");
        assert_eq!(field, "open tokio now");
    }
}
