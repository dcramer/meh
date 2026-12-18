use super::{Actor, Result, answered};
use crate::{
    adapter::{NotStarted, Running},
    store::inbox::news_of,
};
use meh_link::api::Finished;
use meh_proto::{
    content::Block,
    event::{EventKind, Offer, PlanStatus, SETUP_STEP, Step, StepKind, StepStatus, TurnEnd},
    id::{MessageId, QuestionId},
};

pub(in crate::worker) const MOST_SAID: usize = 40_000;
pub(in crate::worker) const MOST_DONE: usize = 8_000;
const LONGEST_SAID: usize = 6_000;
const LONGEST_DONE: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Said,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Heard {
    Message(MessageId),
    Answer(QuestionId),
}

struct Entry {
    part: Part,
    seq: u64,
    heard: Option<Heard>,
    who: String,
    what: String,
}

impl Entry {
    fn text(&self) -> String {
        match self.what.as_str() {
            "" => self.who.clone(),
            what => format!("{}: {what}", self.who),
        }
    }
}

#[derive(Default)]
struct Record {
    has_begun: bool,
    entries: Vec<Entry>,
    question: String,
    offer: Option<Offer>,
    plan: Option<String>,
    not_heard: Vec<u64>,
}

#[derive(Default)]
struct LeftOut {
    is_any: bool,
    last_said: Option<u64>,
}

impl Record {
    fn said(&mut self, seq: u64, who: impl Into<String>, content: &[Block]) -> &mut Entry {
        self.entries.push(Entry {
            part: Part::Said,
            seq,
            heard: None,
            who: who.into(),
            what: cut(&words(content), LONGEST_SAID),
        });
        let last = self.entries.len() - 1;
        &mut self.entries[last]
    }

    fn done(&mut self, seq: u64, who: impl Into<String>, what: &str) {
        let (who, what) = (who.into(), cut(what.trim(), LONGEST_DONE));
        let is_repeated = |last: &Entry| last.who == who && last.what == what;
        if !self.entries.last().is_some_and(is_repeated) {
            self.entries.push(Entry {
                part: Part::Done,
                seq,
                heard: None,
                who,
                what,
            });
        }
    }

    fn leave_out_the_oldest(&mut self) -> LeftOut {
        let (mut said, mut done) = (MOST_SAID, MOST_DONE);
        let mut left_out = LeftOut::default();
        let mut kept = vec![];
        for (at, entry) in std::mem::take(&mut self.entries)
            .into_iter()
            .enumerate()
            .rev()
        {
            let room = match entry.part {
                Part::Said => &mut said,
                Part::Done => &mut done,
            };
            let left = room.checked_sub(entry.text().chars().count());
            *room = left.unwrap_or_default();
            if at == 0 || left.is_some() {
                kept.push(entry);
                continue;
            }
            left_out.is_any = true;
            if entry.part == Part::Said {
                left_out.last_said = left_out.last_said.max(Some(entry.seq));
            }
        }
        kept.reverse();
        self.entries = kept;
        left_out
    }
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}… (cut short)", &text[..end]),
        None => text.to_owned(),
    }
}

fn words(content: &[Block]) -> String {
    let words = content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.clone()),
        Block::Image { name, .. } => Some(match name {
            Some(name) => format!("[a picture, {name}]"),
            None => "[a picture]".to_owned(),
        }),
        Block::Audio { .. } => Some("[a recording]".to_owned()),
        Block::ResourceLink { uri, .. } | Block::Resource { uri, .. } => Some(format!("[{uri}]")),
        Block::Structured { .. } | Block::App { .. } => None,
    });
    words.collect::<Vec<_>>().join("\n")
}

fn doing(step: &Step) -> Option<String> {
    let doing = match step.kind {
        StepKind::Edit => "You edited",
        StepKind::Run => "You ran",
        StepKind::Other => "You used",
        StepKind::Read | StepKind::Search => return None,
    };
    let is_a_helpers = step.helper.is_some();
    match step.status {
        _ if is_a_helpers => None,
        StepStatus::Running => None,
        StepStatus::Failed => Some(format!("{doing}, and it failed")),
        StepStatus::Done => Some(doing.to_owned()),
    }
}

impl Actor {
    pub(super) async fn start_agent(
        &mut self,
        content: &[Block],
        is_news: bool,
    ) -> std::result::Result<(Running, Option<String>), String> {
        let launcher = self.shared.launcher.clone();
        let mut started = launcher.launch(self.how_to_launch()).await;
        if matches!(started, Err(NotStarted::SessionGone)) && self.local.session.is_some() {
            self.session_is_gone();
            started = launcher.launch(self.how_to_launch()).await;
        }
        let running = started.map_err(|error| error.to_string())?;
        let so_far = match self.local.session {
            Some(_) => None,
            None => self
                .so_far(if is_news { content } else { &[] })
                .map_err(|error| error.to_string())?,
        };
        Ok((running, so_far))
    }

    fn session_is_gone(&mut self) {
        self.local.leave_session();
        self.local.starts_over = true;
        self.local.titled = true;
        if let Some(unheard) = &mut self.local.unheard {
            unheard.in_a_new_session = true;
        }
        self.save();
    }

    pub(super) fn say_it_started_over(&mut self) {
        if !std::mem::take(&mut self.local.starts_over) {
            return;
        }
        self.save();
        let harness = self.shared.launcher.harness(self.summary.profile);
        let agent = harness.map_or("The agent", |harness| harness.name());
        let text =
            format!("{agent}'s own record of this thread is gone, so it started over from meh's.");
        self.record(EventKind::note(text));
    }

    fn so_far(&self, news: &[Block]) -> Result<Option<String>> {
        let news: Vec<_> = super::texts(news)
            .chain(self.local.notes.iter().cloned())
            .collect();
        let news = format!("\n\n{}\n\n", news.join("\n\n"));
        let store = &self.shared.store;
        let mut record = Record {
            not_heard: store.with(|store| store.lines_not_heard(self.thread))?,
            ..Record::default()
        };
        let mut after = 0;
        loop {
            let page = self
                .shared
                .store
                .with(|store| store.after(self.thread, after, 500))?;
            let Some(last) = page.last() else { break };
            after = last.seq;
            for event in page {
                self.recall(&mut record, event.seq, event.kind, &news);
            }
        }
        Ok(record.has_begun.then(|| self.tell(record, &news)))
    }

    fn recall(&self, record: &mut Record, seq: u64, kind: EventKind, news: &str) {
        let is_told_now = |text: &str| news.contains(&format!("\n\n{text}\n\n"));
        match kind {
            EventKind::UserMessage {
                id,
                content,
                device,
                from,
                ..
            } => {
                let is_from_a_thread = device.is_none();
                if seq > self.local.delivered {
                    return;
                }
                record.has_begun = true;
                if is_from_a_thread && is_told_now(&words(&content)) {
                    return;
                }
                let who = match from {
                    Some(from) => format!("The thread \"{}\" ({})", from.title, from.thread),
                    None if is_from_a_thread && self.summary.parent.is_some() => {
                        "The thread that started this one".to_owned()
                    }
                    None => "The person".to_owned(),
                };
                record.said(seq, who, &content).heard = Some(Heard::Message(id));
            }
            EventKind::MessageEdited { id, content } => {
                let mut entries = record.entries.iter_mut();
                if let Some(entry) = entries.find(|entry| entry.heard == Some(Heard::Message(id))) {
                    entry.what = cut(&words(&content), LONGEST_SAID);
                }
            }
            EventKind::Delivered { messages, answers } => {
                let messages = messages.into_iter().map(Heard::Message);
                for heard in messages.chain(answers.into_iter().map(Heard::Answer)) {
                    let its = |entry: &Entry| entry.heard == Some(heard);
                    if let Some(at) = record.entries.iter().position(its) {
                        let heard = record.entries.remove(at);
                        record.entries.push(heard);
                    }
                }
            }
            EventKind::MessageRemoved { id } => {
                record
                    .entries
                    .retain(|entry| entry.heard != Some(Heard::Message(id)));
            }
            EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
                record.said(seq, "You", &content);
            }
            EventKind::Asked {
                question, offer, ..
            } => {
                record.said(seq, "You asked", &[Block::text(&question)]);
                record.question = question;
                record.offer = offer;
            }
            EventKind::Answered { id, answer, .. } => {
                let answered = answered(&record.question, record.offer.as_ref(), &answer);
                if !is_told_now(&answered) {
                    let answer = [Block::text(answer)];
                    let entry = record.said(seq, "The person answered", &answer);
                    entry.heard = Some(Heard::Answer(id));
                }
            }
            EventKind::Step(step) if step.id != SETUP_STEP => {
                if let Some(doing) = doing(&step) {
                    record.done(seq, doing, &step.subject);
                }
            }
            EventKind::Suggested(suggestion) => {
                record.done(seq, "You suggested a thread", &suggestion.title);
            }
            EventKind::ThreadSplitOff { thread, title } => {
                let who = format!("That task runs in its own thread, not here ({thread})");
                record.done(seq, who, &title);
            }
            EventKind::SubthreadStarted { thread, title } => {
                record.done(seq, format!("You started the thread {thread}"), &title);
            }
            EventKind::SubthreadFinished { .. } if record.not_heard.contains(&seq) => {}
            EventKind::SubthreadFinished {
                thread,
                title,
                summary,
                end,
                waits_for_you,
            } => {
                let finished = Finished {
                    thread,
                    parent: self.thread,
                    title,
                    summary,
                    end,
                    waits_for_you,
                    line: None,
                };
                let is_news = format!("\n\n{}\n", news_of(&finished));
                if !news.contains(&is_news) {
                    let did = if waits_for_you {
                        "needs the person"
                    } else {
                        "ended"
                    };
                    let who = format!("The thread {thread} {did}");
                    record.said(seq, who, &[Block::text(finished.summary)]);
                }
            }
            EventKind::ThreadTold {
                thread,
                title,
                message,
            } => {
                let who = format!("You told the thread \"{title}\" ({thread})");
                record.said(seq, who, &[Block::text(message)]);
            }
            EventKind::TurnFinished { end, .. } => match end {
                TurnEnd::Finished => {}
                TurnEnd::Interrupted => record.done(seq, "You were stopped here", ""),
                TurnEnd::Failed { error } => record.done(seq, "You failed here", &error),
            },
            EventKind::Plan { items } => {
                let items = items.iter().map(|item| {
                    let status = match item.status {
                        PlanStatus::Pending => "to do",
                        PlanStatus::Doing => "doing",
                        PlanStatus::Done => "done",
                    };
                    format!("- {} ({status})", item.text)
                });
                let items = items.collect::<Vec<_>>().join("\n");
                record.plan = Some(cut(&items, LONGEST_SAID));
            }
            _ => {}
        }
    }

    fn tell(&self, mut record: Record, news: &str) -> String {
        let left_out = record.leave_out_the_oldest();
        let mut about = "You worked on this thread before, but your own record of it is gone, so \
                         this is a new session. Here is what meh wrote down, oldest first. What \
                         you read and what your commands said isn't in it, and what's long is cut \
                         short. All of it has happened, so don't do it or answer it again. Your \
                         work is in this folder and on its branch: look there before you go on. \
                         What comes after this note is new."
            .to_owned();
        if left_out.is_any {
            about.push_str(" It's a long thread, so older parts after the first are left out.");
        }
        if let Some(at) = left_out.last_said {
            let more = format!(
                " thread_read shows what was said there, with thread \"{}\" and at {at} or lower.",
                self.thread
            );
            about.push_str(&more);
        }
        let entries = record.entries.iter().map(Entry::text);
        let plan = record.plan.map(|plan| format!("Your plan:\n{plan}"));
        let pr = self.summary.pr.as_ref();
        let pr = pr.map(|pr| format!("Your pull request: {}", pr.url));
        let open = self.what_is_open(Some(&record.question));
        let open = open.filter(|open| !news.contains(open));
        let waits = self.summary.waits.iter().map(|wait| {
            let what = &wait.text;
            format!("You're still waiting for {what}. meh tells you, so don't wait again.")
        });
        let all = [about].into_iter().chain(entries).chain(plan).chain(pr);
        let all = all.chain(open).chain(waits);
        all.collect::<Vec<_>>().join("\n\n")
    }
}
