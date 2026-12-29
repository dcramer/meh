use super::{Actor, Result, delivery::DeliveryBatch};
use crate::{adapter::Launch, store::Local};
use meh_proto::{
    content::Block,
    event::{
        EventKind, OtherProject, PlanStatus, ReplyTo, SETUP_STEP, SecretRequest, Step, StepKind,
        StepStatus, TurnEnd,
    },
    goal::GoalEnd,
    id::{MessageId, QuestionId},
};
use std::path::Path;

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
    reply_to: Option<ReplyTo>,
}

impl Entry {
    fn text(&self) -> String {
        let reply = self.reply_to.as_ref().map(|reply| {
            let short = cut(&meh_harness::notes::inline(&reply.excerpt), LONGEST_DONE);
            format!(" (in reply to \"{short}\")")
        });
        let reply = reply.as_deref().unwrap_or("");
        match self.what.as_str() {
            "" => format!("{}{reply}", self.who),
            what => format!("{}{reply}: {what}", self.who),
        }
    }
}

#[derive(Default)]
struct Record {
    entries: Vec<Entry>,
    plan: Option<String>,
    is_started_by_a_thread: bool,
}

#[derive(Default)]
struct LeftOut {
    is_any: bool,
    last_said: Option<u64>,
}

impl Record {
    fn has_begun(&self) -> bool {
        self.entries.iter().any(|entry| entry.part == Part::Said)
    }

    fn said(&mut self, seq: u64, who: impl Into<String>, content: &[Block]) -> &mut Entry {
        self.entries.push(Entry {
            part: Part::Said,
            seq,
            heard: None,
            who: who.into(),
            what: cut(&words(content), LONGEST_SAID),
            reply_to: None,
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
                reply_to: None,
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

fn in_its_project(project: Option<&OtherProject>) -> String {
    project.map_or_else(String::new, |its| format!(" in the project {}", its.name))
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
    pub(super) fn how_to_launch(&self, local: &Local) -> Launch {
        let title = self.summary.title.clone();
        Launch {
            thread: self.thread,
            title: local.titled.then_some(title),
            profile: self.summary.profile,
            folder: self.shared.habitat(self.thread, local).runs_in(),
            resume: local.session.clone(),
            counted: local.counted.clone(),
            has_no_plans: local.has_no_plans,
            choice: self.summary.choice.clone(),
            port: local.port,
        }
    }

    pub(super) fn why_it_started_over(&self) -> EventKind {
        let harness = self.shared.catalog.harness(self.summary.profile);
        let agent = harness.map_or("The agent", |harness| harness.name());
        EventKind::note(format!(
            "{agent}'s own record of this thread is gone, so it started over from meh's."
        ))
    }

    pub(super) fn so_far(&self, batch: &DeliveryBatch) -> Result<Option<String>> {
        let store = &self.shared.store;
        let not_heard = store.with(|store| store.lines_not_heard(self.thread))?;
        let mut record = Record::default();
        let mut after = 0;
        loop {
            let page = self
                .shared
                .look_up(|reads| reads.after(self.thread, after, 500))?;
            let Some(last) = page.last() else { break };
            after = last.seq;
            for event in page {
                if !not_heard.contains(&event.seq) {
                    self.recall(&mut record, event.seq, event.kind);
                }
            }
        }
        let open = self
            .what_is_open(batch)
            .filter(|_| !batch.has_continuation());
        let open = open.into_iter().chain(self.its_open_goal(batch)).collect();
        Ok(record.has_begun().then(|| self.tell_so_far(record, open)))
    }

    fn recall(&self, record: &mut Record, seq: u64, kind: EventKind) {
        match kind {
            EventKind::Created { parent, .. } => record.is_started_by_a_thread = parent.is_some(),
            EventKind::UserMessage {
                id,
                content,
                device,
                from,
                reply_to,
                ..
            } => {
                let is_from_a_thread = device.is_none();
                let who = match from {
                    Some(from) => format!("The thread \"{}\" ({})", from.title, from.thread),
                    None if is_from_a_thread && record.is_started_by_a_thread => {
                        "The thread that started this one".to_owned()
                    }
                    None => "The person".to_owned(),
                };
                let entry = record.said(seq, who, &content);
                entry.heard = Some(Heard::Message(id));
                entry.reply_to = reply_to;
            }
            EventKind::MessageEdited { id, content } => {
                for entry in &mut record.entries {
                    if entry.heard == Some(Heard::Message(id)) {
                        entry.what = cut(&words(&content), LONGEST_SAID);
                    }
                    if let Some(reply) = &mut entry.reply_to
                        && reply.message == id
                        && !reply.is_selection
                        && let Some((opening, _)) = meh_proto::excerpt::reply_opening(&content)
                    {
                        reply.excerpt = opening;
                    }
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
                for entry in &mut record.entries {
                    if entry
                        .reply_to
                        .as_ref()
                        .is_some_and(|reply| reply.message == id)
                    {
                        entry.reply_to = None;
                    }
                }
            }
            EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
                record.said(seq, "You", &content);
            }
            EventKind::Asked { question, .. } => {
                record.said(seq, "You asked", &[Block::text(&question)]);
            }
            EventKind::Answered {
                id, answer, from, ..
            } => {
                let answer = [Block::text(answer)];
                let who = match from {
                    Some(from) => format!(
                        "The thread \"{}\" ({}), not the person, answered",
                        from.title, from.thread
                    ),
                    None => "The person answered".to_owned(),
                };
                let entry = record.said(seq, who, &answer);
                entry.heard = Some(Heard::Answer(id));
            }
            EventKind::QuestionWithdrawn {
                question,
                dismissed,
                ..
            } => {
                let how = match dismissed {
                    true => "The person dismissed your question without answering",
                    false => "Your question was withdrawn unanswered",
                };
                record.done(seq, how, &question);
            }
            EventKind::SecretAsked(SecretRequest { name, why, .. }) => {
                let asked = [Block::text(format!("{name}. {why}"))];
                record.said(seq, "You asked the person for a secret", &asked);
            }
            EventKind::SecretGiven { name, path, .. } => {
                let place = match Path::new(&path).is_file() {
                    true => format!("{name}, in {path}. Don't print it."),
                    false => format!("{name}, which is deleted by now. Ask again if you need it"),
                };
                record.said(seq, "The person gave you", &[Block::text(place)]);
            }
            EventKind::SecretDeclined { name, .. } => {
                record.said(
                    seq,
                    "The person didn't want to give you",
                    &[Block::text(name)],
                );
            }
            EventKind::SecretWithdrawn { name, .. } => {
                record.done(seq, "What you asked the person for was withdrawn", &name);
            }
            EventKind::Step(step) if step.id != SETUP_STEP => {
                if let Some(doing) = doing(&step) {
                    record.done(seq, doing, &step.subject);
                }
            }
            EventKind::Suggested(suggestion) => {
                let place = in_its_project(suggestion.project.as_ref());
                let kind = match suggestion.subthread {
                    true => "a subthread",
                    false => "a thread",
                };
                let did = format!("You suggested {kind}{place}");
                record.done(seq, did, &suggestion.title);
            }
            EventKind::SuggestionOver {
                end:
                    meh_proto::event::SuggestionEnd::Started {
                        thread, subthread, ..
                    },
                ..
            } => {
                let kind = match subthread {
                    true => "subthread",
                    false => "thread",
                };
                record.done(
                    seq,
                    format!("The person started that suggested {kind}"),
                    &thread.to_string(),
                );
            }
            EventKind::ThreadSplitOff {
                thread,
                title,
                project,
                subthread,
            } => {
                let place = in_its_project(project.as_ref());
                let kind = match subthread {
                    true => "a subthread",
                    false => "its own thread",
                };
                let who = format!("That task runs in {kind}{place}, not here ({thread})");
                record.done(seq, who, &title);
            }
            EventKind::SubthreadStarted { thread, title, .. } => {
                record.done(seq, format!("You started the thread {thread}"), &title);
            }
            EventKind::SubthreadAdopted { thread, title } => {
                record.done(seq, format!("You adopted the thread {thread}"), &title);
            }
            EventKind::SubthreadFinished {
                thread,
                summary,
                waits_for_you,
                ..
            } => {
                let did = if waits_for_you {
                    "needs the person"
                } else {
                    "ended"
                };
                let who = format!("The thread {thread} {did}");
                record.said(seq, who, &[Block::text(summary)]);
            }
            EventKind::ThreadTold {
                thread,
                title,
                message,
                files,
            } => {
                let who = format!("You told the thread \"{title}\" ({thread})");
                let said: Vec<_> = files.into_iter().chain([Block::text(message)]).collect();
                record.said(seq, who, &said);
            }
            EventKind::GoalEdited { text, .. } => {
                let who = "The person changed the goal to".to_owned();
                record.said(seq, who, &[Block::text(text)]);
            }
            EventKind::GoalOver { end, note, .. } => {
                let how = match end {
                    GoalEnd::Met => "You met the goal",
                    GoalEnd::Dropped => "You dropped the goal, as the person said",
                    GoalEnd::Cleared | GoalEnd::Unknown => "The person cleared the goal",
                };
                record.done(seq, how, &note);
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

    fn tell_so_far(&self, mut record: Record, open: Vec<String>) -> String {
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
        let unfinished: Vec<_> = self.summary.open_pull_requests().collect();
        let prs = match unfinished.as_slice() {
            [] | [_] => self.summary.pr.iter().collect(),
            _ => unfinished,
        };
        let prs = prs
            .into_iter()
            .map(|pr| format!("Your pull request: {}", pr.url));
        let waits = self.summary.waits.iter().map(|wait| {
            let what = &wait.text;
            format!("You're still waiting for {what}. meh tells you, so don't wait again.")
        });
        let all = [about].into_iter().chain(entries).chain(plan).chain(prs);
        let all = all.chain(open).chain(waits);
        all.collect::<Vec<_>>().join("\n\n")
    }
}
