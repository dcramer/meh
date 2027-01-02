use crate::{
    content::{Block, texts},
    event::{Event, EventKind, Step, StepStatus},
    excerpt::{plain, unmarked},
    id::MessageId,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needle(String);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Matches {
    pub seq: u64,
    pub count: usize,
}

impl Needle {
    pub fn new(words: &str) -> Option<Self> {
        let folded = fold(words.trim());
        (!folded.is_empty()).then_some(Self(folded))
    }

    pub fn newest_first(self) -> Finder {
        Finder {
            needle: self,
            replaced: HashSet::new(),
        }
    }

    fn count(&self, text: &str) -> usize {
        fold(text).matches(&self.0).count()
    }

    fn in_event(&self, seq: u64, kind: &EventKind) -> Option<Matches> {
        let count = match kind {
            EventKind::Step(step) if step.status == StepStatus::Running => return None,
            EventKind::Step(step) => self.count(&step_line(step)) + self.count(&printed(step)),
            kind => {
                let shown = shown(&said(kind)?);
                self.count(&shown)
                    .max(self.count(&without_emphasis(&shown)))
            }
        };
        (count > 0).then_some(Matches { seq, count })
    }
}

pub struct Finder {
    needle: Needle,
    replaced: HashSet<MessageId>,
}

impl Finder {
    pub fn look(&mut self, event: &Event) -> Option<Matches> {
        let is_replaced = match &event.kind {
            EventKind::MessageRemoved { id } => {
                self.replaced.insert(*id);
                true
            }
            EventKind::MessageEdited { id, .. } => !self.replaced.insert(*id),
            EventKind::UserMessage { id, .. } => self.replaced.contains(id),
            _ => false,
        };
        (!is_replaced)
            .then(|| self.needle.in_event(event.seq, &event.kind))
            .flatten()
    }
}

pub fn said(kind: &EventKind) -> Option<String> {
    Some(match kind {
        EventKind::UserMessage { content, .. }
        | EventKind::MessageEdited { content, .. }
        | EventKind::AgentMessage { content, .. }
        | EventKind::Replied { content, .. } => text(content),
        EventKind::Asked { question, .. } => question.clone(),
        EventKind::SecretAsked(its) => format!("{}\n{}", its.name, its.why),
        EventKind::Answered { answer, .. } => answer.clone(),
        EventKind::Suggested(it) => format!("{}\n{}", it.title, it.why),
        EventKind::PrChanged { pr, note } if !note.is_empty() => {
            let number = format!("#{}", pr.number);
            match note.contains(&number) {
                true => note.clone(),
                false => format!("{number}: {note}"),
            }
        }
        _ => return None,
    })
}

pub fn step_line(step: &Step) -> String {
    let files = step.files.iter().map(|file| file.path.as_str());
    let files = files.filter(|path| !step.subject.contains(path));
    let all = std::iter::once(step.subject.as_str()).chain(files);
    all.collect::<Vec<_>>().join("\n")
}

fn text(content: &[Block]) -> String {
    texts(content).collect::<Vec<_>>().join("\n")
}

fn printed(step: &Step) -> String {
    without_colours(&text(&step.result))
}

fn without_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("\x1b[") {
        let code = &rest[at + 2..];
        let end = code.find(|c: char| !(c.is_ascii_digit() || matches!(c, ';' | '?')));
        let ends = end.filter(|&end| code[end..].starts_with(|c: char| c.is_ascii_alphabetic()));
        out.push_str(&rest[..at]);
        rest = match ends {
            Some(end) => &code[end + 1..],
            None => {
                out.push_str("\x1b[");
                code
            }
        };
    }
    out.push_str(rest);
    out
}

fn shown(markdown: &str) -> String {
    let mut in_code = false;
    let mut out = String::with_capacity(markdown.len());
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code = !in_code;
        } else if in_code {
            out.push_str(line);
        } else {
            out.push_str(&plain(unmarked(trimmed)));
        }
        out.push('\n');
    }
    out
}

fn without_emphasis(shown: &str) -> String {
    shown.replace(['*', '_', '~', '\\'], "")
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if !letter.is_whitespace() {
            out.extend(letter.to_lowercase());
            continue;
        }
        let mut lines = usize::from(letter == '\n');
        while let Some(more) = letters.next_if(|more| more.is_whitespace()) {
            lines += usize::from(more == '\n');
        }
        out.push(if lines > 1 { '\n' } else { ' ' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{event::StepKind, id::DeviceId};

    fn step(subject: &str, output: &str, status: StepStatus) -> EventKind {
        EventKind::Step(Step {
            id: "1".into(),
            kind: StepKind::Run,
            subject: subject.into(),
            status,
            files: vec![],
            result: vec![Block::text(output)],
            helper: None,
            tool: None,
            brief: None,
            about: None,
            mcp: None,
        })
    }

    fn count(words: &str, kind: &EventKind) -> usize {
        let found = Needle::new(words).unwrap().in_event(1, kind);
        found.map_or(0, |found| found.count)
    }

    fn asks(text: &str) -> EventKind {
        EventKind::Answered {
            id: crate::id::QuestionId::made_at(1),
            answer: text.into(),
            device: DeviceId::made_at(1),
            queued: false,
            from: None,
        }
    }

    #[test]
    fn it_finds_what_people_read_and_not_how_its_written() {
        let said =
            asks("Keep the **redirect** token.\n- See [the Redirect](https://a.example/redirect)");
        assert_eq!(count("redirect", &said), 2);
        assert_eq!(count("the redirect token", &said), 1);
        assert_eq!(count("a.example", &said), 0);
        assert_eq!(count("**", &asks("```\n2 ** 3\n```")), 1);
    }

    #[test]
    fn emphasis_hides_no_words() {
        for said in [
            "the *redirect* token",
            "the _redirect_ token",
            "the ~~redirect~~ token",
        ] {
            assert_eq!(count("the redirect token", &asks(said)), 1, "{said}");
        }
        assert_eq!(count("a_name", &asks("It's *a_name* now")), 1);
    }

    #[test]
    fn words_over_two_lines_are_found_but_not_over_two_paragraphs() {
        assert_eq!(count("one two", &asks("one\ntwo")), 1);
        assert_eq!(count("one two", &asks("one\n\ntwo")), 0);
    }

    #[test]
    fn nothing_typed_finds_nothing() {
        assert_eq!(Needle::new("  \n"), None);
        assert_eq!(Needle::new(" A b "), Needle::new("a B"));
    }

    #[test]
    fn a_step_has_its_command_and_what_it_printed() {
        let output = "a \x1b[31mredi\x1b[0mrect\nRedirect";
        assert_eq!(
            count("redirect", &step("rg redirect", output, StepStatus::Done)),
            3
        );
        let running = step("rg redirect", "", StepStatus::Running);
        assert_eq!(
            count("redirect", &running),
            0,
            "it's said again once it's done"
        );
    }

    #[test]
    fn a_message_counts_as_it_reads_now() {
        let [kept, edited, removed] = [1, 2, 3].map(MessageId::made_at);
        let says = |id, text: &str| {
            serde_json::from_value::<EventKind>(serde_json::json!({
                "kind": "user_message", "id": id, "device": DeviceId::made_at(1),
                "content": [Block::text(text)],
            }))
            .unwrap()
        };
        let edits = |text: &str| EventKind::MessageEdited {
            id: edited,
            content: vec![Block::text(text)],
        };
        let all = [
            says(kept, "token"),
            says(edited, "token"),
            says(removed, "token"),
            edits("token again"),
            edits("the token"),
            EventKind::MessageRemoved { id: removed },
        ];
        let events = all.into_iter().zip(1..).map(|(kind, seq)| Event {
            seq,
            at_ms: 1,
            kind,
        });
        let mut finder = Needle::new("token").unwrap().newest_first();
        let events: Vec<_> = events.collect();
        let found = events.iter().rev().filter_map(|event| finder.look(event));
        assert_eq!(found.map(|its| its.seq).collect::<Vec<_>>(), [5, 1]);
    }
}
