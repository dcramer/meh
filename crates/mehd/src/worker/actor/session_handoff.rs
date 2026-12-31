use super::{Actor, Result, delivery::DeliveryBatch};
use crate::{
    adapter::Launch,
    habitat::{HabitatLocation, WorktreeState},
    store::Local,
};
use meh_proto::{
    content::Block,
    event::{
        EventKind, OtherProject, PlanStatus, ReplyTo, SETUP_STEP, SecretRequest, Step, StepKind,
        StepStatus, TurnEnd,
    },
    goal::GoalEnd,
    id::{MessageId, QuestionId, SecretRequestId, ThreadId},
};
use std::{path::Path, time::Duration};

pub(in crate::worker) const MOST_SAID: usize = 40_000;
pub(in crate::worker) const MOST_DONE: usize = 8_000;
const LONGEST_SAID: usize = 6_000;
const LONGEST_DONE: usize = 200;
const MOST_FILES: usize = 30;
const READ_MOST: usize = 20;
const MOST_MARKER_COUNT: usize = 99_999;
const MOST_MARKER_AT: u64 = 9_999_999;
const MARKER_ALLOWANCE: usize = 75;
const FILE_STATE_TIMEOUT: Duration = Duration::from_secs(1);
const STARTED_OVER: &str = "You worked on this thread before, but your own record of it is \
    gone, so this is a new session. Here is what meh wrote down, oldest first. What you read \
    and what your commands said isn't in it, and what's long is cut short. All of it has \
    happened, so don't do it or answer it again.";

#[derive(Clone, Copy, Debug)]
struct Limits {
    most_said: usize,
    most_done: usize,
    longest_said: usize,
    longest_done: usize,
    most_files: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            most_said: MOST_SAID,
            most_done: MOST_DONE,
            longest_said: LONGEST_SAID,
            longest_done: LONGEST_DONE,
            most_files: MOST_FILES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Worktree,
    Folder,
    Space,
    Chat,
}

impl Place {
    fn of(lives_in: &HabitatLocation, is_chat: bool) -> Self {
        match lives_in {
            HabitatLocation::Folder => Self::Folder,
            HabitatLocation::Space => Self::Space,
            HabitatLocation::Host | HabitatLocation::Sandbox(_) if is_chat => Self::Chat,
            HabitatLocation::Host | HabitatLocation::Sandbox(_) => Self::Worktree,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Heard {
    Message(MessageId),
    Answer(QuestionId),
    Question(QuestionId),
    SecretAsked(SecretRequestId),
    Secret(SecretRequestId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    PersonMessage,
    OtherThreadMessage,
    PersonAnswer,
    OtherThreadAnswer,
    PersonOther,
    AgentAnswer,
    AgentSaid,
    OtherThreadSaid,
    Done,
}

impl Kind {
    fn is_person(self) -> bool {
        matches!(
            self,
            Self::PersonMessage | Self::PersonAnswer | Self::PersonOther
        )
    }

    fn is_read_message(self) -> bool {
        matches!(
            self,
            Self::PersonMessage | Self::OtherThreadMessage | Self::AgentAnswer
        )
    }

    fn is_other_thread(self) -> bool {
        matches!(
            self,
            Self::OtherThreadMessage | Self::OtherThreadAnswer | Self::OtherThreadSaid
        )
    }

    fn is_agent(self) -> bool {
        matches!(self, Self::AgentAnswer | Self::AgentSaid)
    }
}

struct Entry {
    kind: Kind,
    seq: u64,
    heard: Option<Heard>,
    who: String,
    what: String,
    reply_to: Option<ReplyTo>,
    times: usize,
    final_answer: bool,
    turn: u64,
}

impl Entry {
    fn text(&self, limits: Limits) -> String {
        let reply = self
            .reply_to
            .as_ref()
            .map(|reply| super::replies::format_for_handoff(reply, limits.longest_done));
        let reply = reply.as_deref().unwrap_or("");
        let longest = match self.kind {
            Kind::Done => limits.longest_done,
            _ => limits.longest_said,
        };
        let what = match self.kind {
            Kind::Done => cut(&self.what, longest),
            _ => cut_message(&self.what, longest, self.seq, self.kind.is_read_message()),
        };
        let mut text = match what.as_str() {
            "" => format!("{}{reply}", self.who),
            what => format!("{}{reply}: {what}", self.who),
        };
        if self.times > 1 {
            text.push_str(&format!(" ({} times)", self.times));
        }
        text
    }
}

#[derive(Default)]
struct Record {
    entries: Vec<Entry>,
    plan: Option<String>,
    started_by: Option<ThreadId>,
    turn: u64,
}

impl Record {
    fn has_begun(&self) -> bool {
        self.entries.iter().any(|entry| entry.kind != Kind::Done)
    }

    fn said(
        &mut self,
        seq: u64,
        kind: Kind,
        who: impl Into<String>,
        content: &[Block],
    ) -> &mut Entry {
        self.entries.push(Entry {
            kind,
            seq,
            heard: None,
            who: who.into(),
            what: words(content),
            reply_to: None,
            times: 1,
            final_answer: false,
            turn: self.turn,
        });
        let last = self.entries.len() - 1;
        &mut self.entries[last]
    }

    fn done(&mut self, seq: u64, who: impl Into<String>, what: &str) {
        self.done_with(seq, who, what, true);
    }

    fn done_with(&mut self, seq: u64, who: impl Into<String>, what: &str, counts: bool) {
        let (who, what) = (who.into(), what.trim().to_owned());
        if let Some(last) = self.entries.last_mut()
            && last.kind == Kind::Done
            && last.who == who
            && last.what == what
        {
            if counts {
                last.times += 1;
            }
            return;
        }
        self.entries.push(Entry {
            kind: Kind::Done,
            seq,
            heard: None,
            who,
            what,
            reply_to: None,
            times: 1,
            final_answer: false,
            turn: self.turn,
        });
    }

    fn end_turn(&mut self, finished: bool) {
        let turn = self.turn;
        if finished
            && let Some(answer) = self
                .entries
                .iter_mut()
                .rev()
                .find(|entry| entry.kind == Kind::AgentAnswer && entry.turn == turn)
        {
            answer.final_answer = true;
        }
        self.turn += 1;
    }
}

#[derive(Default)]
struct Tail {
    open: Vec<String>,
    prs: Vec<String>,
    waits: Vec<String>,
}

struct Chosen {
    selected: Vec<bool>,
}

fn entry_len(entry: &Entry, limits: Limits) -> usize {
    entry.text(limits).chars().count()
}

fn dependency_of(entry: &Entry) -> Option<Heard> {
    match (entry.kind, entry.heard) {
        (Kind::PersonAnswer | Kind::OtherThreadAnswer, Some(Heard::Answer(id))) => {
            Some(Heard::Question(id))
        }
        (Kind::PersonOther, Some(Heard::Secret(id))) => Some(Heard::SecretAsked(id)),
        _ => None,
    }
}

fn dependency_index(entries: &[Entry], at: usize) -> Option<usize> {
    let needed = dependency_of(&entries[at])?;
    entries.iter().position(|entry| entry.heard == Some(needed))
}

fn fit(
    entries: &[Entry],
    costs: &[usize],
    selected: &mut [bool],
    at: usize,
    cost: usize,
    room: &mut usize,
) -> bool {
    if selected[at] {
        return true;
    }
    let mut cost = cost;
    let dependency_at = dependency_index(entries, at);
    if let Some(dependency_at) = dependency_at
        && !selected[dependency_at]
    {
        cost = cost.saturating_add(costs[dependency_at]);
    }
    if cost > *room {
        return false;
    }
    *room -= cost;
    selected[at] = true;
    if let Some(dependency_at) = dependency_at {
        selected[dependency_at] = true;
    }
    true
}

#[derive(Clone, Copy)]
enum Group {
    Person,
    OtherThread,
    FinalAnswer,
    AgentRest,
}

impl Group {
    fn has(self, entry: &Entry) -> bool {
        match self {
            Self::Person => entry.kind.is_person(),
            Self::OtherThread => entry.kind.is_other_thread(),
            Self::FinalAnswer => entry.kind == Kind::AgentAnswer && entry.final_answer,
            Self::AgentRest => entry.kind.is_agent() && !entry.final_answer,
        }
    }

    fn stops_at_first_miss(self) -> bool {
        !matches!(self, Self::Person)
    }
}

fn choose(entries: &[Entry], limits: Limits) -> Chosen {
    let mut selected = vec![false; entries.len()];
    let lengths: Vec<usize> = entries
        .iter()
        .map(|entry| entry_len(entry, limits))
        .collect();
    let costs: Vec<usize> = lengths
        .iter()
        .map(|length| length.saturating_add(MARKER_ALLOWANCE))
        .collect();
    let person_messages: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.kind == Kind::PersonMessage)
        .map(|(at, _)| at)
        .collect();
    let agent_answers: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.kind == Kind::AgentAnswer)
        .map(|(at, _)| at)
        .collect();
    let mut always_at = vec![];
    if let Some(&first) = person_messages.first() {
        always_at.push(first);
    }
    if let Some(&last) = person_messages.last()
        && !always_at.contains(&last)
    {
        always_at.push(last);
    }
    if let Some(&last) = agent_answers.last()
        && !always_at.contains(&last)
    {
        always_at.push(last);
    }
    let mut said_used: usize = 0;
    for at in always_at {
        selected[at] = true;
        said_used = said_used.saturating_add(costs[at]);
    }
    let mut said_room = limits
        .most_said
        .saturating_sub(said_used)
        .saturating_sub(MARKER_ALLOWANCE);

    let groups = [
        Group::Person,
        Group::OtherThread,
        Group::FinalAnswer,
        Group::AgentRest,
    ];
    for group in groups {
        for at in (0..entries.len()).rev() {
            if selected[at] || !group.has(&entries[at]) {
                continue;
            }
            if !fit(
                entries,
                &costs,
                &mut selected,
                at,
                costs[at],
                &mut said_room,
            ) && group.stops_at_first_miss()
            {
                break;
            }
        }
    }
    let mut done_room = limits.most_done.saturating_sub(MARKER_ALLOWANCE);
    for at in (0..entries.len()).rev() {
        if entries[at].kind != Kind::Done {
            continue;
        }
        let needs_marker = at > 0 && entries[at - 1].kind != Kind::Done && !selected[at - 1];
        let cost = match needs_marker {
            true => lengths[at].saturating_add(MARKER_ALLOWANCE),
            false => lengths[at],
        };
        if !fit(entries, &costs, &mut selected, at, cost, &mut done_room) {
            break;
        }
    }
    Chosen { selected }
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}… (cut short)", &text[..end]),
        None => text.to_owned(),
    }
}

fn cut_note(missing: usize, seq: Option<u64>) -> String {
    match seq {
        Some(seq) => {
            format!(" … ({missing} characters left out; message {seq}, see thread_read) … ")
        }
        None => format!(" … ({missing} characters left out) … "),
    }
}

fn cut_message(text: &str, most: usize, seq: u64, is_read: bool) -> String {
    let total = text.chars().count();
    if total <= most {
        return text.to_owned();
    }
    let seq = is_read.then_some(seq);
    let longest_note = cut_note(total, seq);
    let keep = most.saturating_sub(longest_note.chars().count());
    let head = keep / 2;
    let tail = keep - head;
    let missing = total - keep;
    let note = cut_note(missing, seq);
    let head_end = text
        .char_indices()
        .nth(head)
        .map_or(text.len(), |(at, _)| at);
    let tail_start = text
        .char_indices()
        .nth(total - tail)
        .map_or(text.len(), |(at, _)| at);
    format!("{}{}{}", &text[..head_end], note, &text[tail_start..])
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

fn plural(count: usize) -> &'static str {
    match count {
        1 => "",
        _ => "s",
    }
}

struct Gap {
    text: String,
    has_messages: bool,
}

fn marker_at(messages: &[u64]) -> u64 {
    let mut sorted = messages.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

fn marker_count(count: usize) -> String {
    match count > MOST_MARKER_COUNT {
        true => "99999+".to_owned(),
        false => count.to_string(),
    }
}

fn marker_seq(at: u64) -> String {
    match at > MOST_MARKER_AT {
        true => "99999+".to_owned(),
        false => at.to_string(),
    }
}

fn marker_text(messages: usize, other: usize, steps: usize, at: Option<u64>) -> String {
    let mut counts = vec![];
    if messages > 0 {
        counts.push(format!(
            "{} message{}",
            marker_count(messages),
            plural(messages)
        ));
    }
    if other > 0 {
        counts.push(format!(
            "{} other item{}",
            marker_count(other),
            plural(other)
        ));
    }
    if steps > 0 {
        counts.push(format!("{} step{}", marker_count(steps), plural(steps)));
    }
    let what = match counts.len() {
        0 => String::new(),
        1 => counts[0].clone(),
        2 => format!("{} and {}", counts[0], counts[1]),
        _ => {
            let last = counts.pop().unwrap_or_default();
            format!("{} and {}", counts.join(", "), last)
        }
    };
    match at {
        Some(at) => format!("[{what} left out, at {}]", marker_seq(at)),
        None => format!("[{what} left out]"),
    }
}

fn gap(omitted: &[usize], entries: &[Entry]) -> Gap {
    let mut messages = vec![];
    let mut other = 0;
    let mut steps = 0;
    for &at in omitted {
        let entry = &entries[at];
        if entry.kind.is_read_message() {
            messages.push(entry.seq);
        } else if entry.kind == Kind::Done {
            steps += 1;
        } else {
            other += 1;
        }
    }
    let has_messages = !messages.is_empty();
    let at = has_messages.then(|| marker_at(&messages));
    let text = marker_text(messages.len(), other, steps, at);
    Gap { text, has_messages }
}

fn place_words(place: Place) -> &'static str {
    match place {
        Place::Worktree => "Your work is in this worktree.",
        Place::Folder => "Your work is in this project folder.",
        Place::Space => "Your work is in this Space's folder, which has no branch.",
        Place::Chat => "Your work is in this chat's folder.",
    }
}

fn append_files(text: &mut String, files: &[crate::habitat::ChangedFile], limits: Limits) {
    let shown = files.len().min(limits.most_files);
    for file in &files[..shown] {
        let mut states = vec![];
        if file.uncommitted {
            states.push("uncommitted");
        }
        if file.untracked {
            states.push("untracked");
        }
        if states.is_empty() {
            states.push("committed");
        }
        text.push_str(&format!("\n- {} ({})", file.path, states.join(", ")));
    }
    if files.len() > shown {
        let more = files.len() - shown;
        text.push_str(&format!("\n({more} more file{} not shown)", plural(more)));
    }
}

fn file_state_words(files: &WorktreeState, place: Place, limits: Limits) -> Option<String> {
    match place {
        Place::Folder | Place::Space => None,
        Place::Worktree => {
            let branch = match &files.branch {
                Some(branch) => format!("on branch \"{branch}\""),
                None => "on no branch (detached HEAD)".to_owned(),
            };
            if files.files.is_empty() {
                return Some(format!(
                    "The files right now are {branch}, with no changes since the branch started."
                ));
            }
            let mut text = format!(
                "The files right now are {branch}. {} changed file{} since the branch started:",
                files.files.len(),
                plural(files.files.len())
            );
            append_files(&mut text, &files.files, limits);
            Some(text)
        }
        Place::Chat => {
            if files.files.is_empty() {
                return Some("This chat's folder has no changed files right now.".to_owned());
            }
            let mut text = format!(
                "Files in this chat's folder right now ({} changed):",
                files.files.len()
            );
            append_files(&mut text, &files.files, limits);
            Some(text)
        }
    }
}

struct Briefing<'a> {
    thread: ThreadId,
    record: &'a Record,
    chosen: &'a Chosen,
    files: Option<&'a WorktreeState>,
    place: Place,
    tail: &'a Tail,
    limits: Limits,
}

fn write_briefing(opening: &str, briefing: &Briefing<'_>) -> String {
    let (thread, record, chosen, files, place, tail, limits) = (
        briefing.thread,
        briefing.record,
        briefing.chosen,
        briefing.files,
        briefing.place,
        briefing.tail,
        briefing.limits,
    );
    let mut body = vec![];
    let mut omitted = vec![];
    let mut has_message_gap = false;
    let mut has_cut_message = false;
    for (at, entry) in record.entries.iter().enumerate() {
        if chosen.selected.get(at).copied().unwrap_or(false) {
            if !omitted.is_empty() {
                let gap = gap(&omitted, &record.entries);
                has_message_gap |= gap.has_messages;
                body.push(gap.text);
                omitted.clear();
            }
            if entry.kind.is_read_message() && entry.what.chars().count() > limits.longest_said {
                has_cut_message = true;
            }
            body.push(entry.text(limits));
        } else {
            omitted.push(at);
        }
    }
    if !omitted.is_empty() {
        let gap = gap(&omitted, &record.entries);
        has_message_gap |= gap.has_messages;
        body.push(gap.text);
    }
    let mut header = vec![];
    let opening = opening.trim();
    if !opening.is_empty() {
        header.push(opening.to_owned());
    }
    header.push(place_words(place).to_owned());
    if let Some(files) = files
        && let Some(state) = file_state_words(files, place, limits)
    {
        header.push(state);
    }
    if has_message_gap || has_cut_message {
        let look_up_cut = "For a cut message, call it with at set to the message's seq; when it \
                            returns next_text_offset, call again with the same at and text_offset \
                            set to next_text_offset, until it is no longer truncated.";
        let text = match (has_message_gap, has_cut_message) {
            (true, false) => format!(
                "Where parts are left out, call thread_read with thread \"{thread}\" and at the \
                 marker's seq (limit {READ_MOST}) to see the messages there."
            ),
            (false, true) => format!(
                "For a cut message, call thread_read with thread \"{thread}\" and at set to the \
                 message's seq; when it returns next_text_offset, call again with the same at and \
                 text_offset set to next_text_offset, until it is no longer truncated."
            ),
            (true, true) => format!(
                "Where parts are left out, call thread_read with thread \"{thread}\" and at the \
                 marker's seq (limit {READ_MOST}) to see the messages there. {look_up_cut}"
            ),
            (false, false) => unreachable!(),
        };
        header.push(text);
    }
    header.push(
        "If the files disagree with this record, the files are right. Look there before you go \
         on. What comes after this note is new."
            .to_owned(),
    );
    let mut parts = vec![header.join("\n")];
    parts.extend(body);
    if let Some(plan) = &record.plan {
        parts.push(format!("Your plan:\n{}", cut(plan, limits.longest_said)));
    }
    parts.extend(tail.prs.iter().cloned());
    parts.extend(tail.open.iter().cloned());
    parts.extend(tail.waits.iter().cloned());
    parts.join("\n\n")
}

impl Actor {
    pub(super) fn how_to_launch(&self, local: &Local) -> Launch {
        let title = self.summary.title.clone();
        Launch {
            thread: self.thread,
            title: local.titled.then_some(title),
            profile: self.summary.profile,
            folder: self.shared.habitat(self.thread, local).work_dir(),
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

    pub(super) async fn so_far(&mut self, batch: &DeliveryBatch) -> Result<Option<String>> {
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
        if !record.has_begun() {
            return Ok(None);
        }
        let open = self
            .what_is_open(batch)
            .filter(|_| !batch.has_continuation());
        let tail = Tail {
            open: open.into_iter().chain(self.its_open_goal(batch)).collect(),
            prs: {
                let unfinished: Vec<_> = self.summary.open_pull_requests().collect();
                let prs = match unfinished.as_slice() {
                    [] | [_] => self.summary.pr.iter().collect(),
                    _ => unfinished,
                };
                prs.into_iter()
                    .map(|pr| format!("Your pull request: {}", pr.url))
                    .collect()
            },
            waits: self
                .summary
                .waits
                .iter()
                .map(|wait| {
                    let what = &wait.text;
                    format!("You're still waiting for {what}. meh tells you, so don't wait again.")
                })
                .collect(),
        };
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let place = Place::of(&self.local.lives_in, self.local.is_chat);
        let files = match place {
            Place::Folder | Place::Space => None,
            Place::Worktree | Place::Chat => self.file_state().await,
        };
        Ok(Some(write_briefing(
            STARTED_OVER,
            &Briefing {
                thread: self.thread,
                record: &record,
                chosen: &chosen,
                files: files.as_ref(),
                place,
                tail: &tail,
                limits,
            },
        )))
    }

    async fn file_state(&mut self) -> Option<WorktreeState> {
        let habitat = self.shared.habitat(self.thread, &self.local);
        match tokio::time::timeout(FILE_STATE_TIMEOUT, habitat.worktree_state()).await {
            Ok(Ok(state)) => Some(state),
            Ok(Err(error)) => {
                tracing::warn!(
                    "gen_ai.conversation.id" = %self.thread,
                    "exception.message" = %error,
                    "couldn't read the state of the files for the briefing"
                );
                None
            }
            Err(_) => {
                tracing::warn!(
                    "gen_ai.conversation.id" = %self.thread,
                    "exception.message" = "it took too long",
                    "couldn't read the state of the files for the briefing"
                );
                None
            }
        }
    }

    fn recall(&self, record: &mut Record, seq: u64, kind: EventKind) {
        match kind {
            EventKind::Created { parent, .. } => record.started_by = parent,
            EventKind::UserMessage {
                id,
                content,
                device,
                from,
                reply_to,
                ..
            } => {
                let (kind, who) = match &from {
                    Some(from) => {
                        let kind = match record.started_by == Some(from.thread) {
                            true => Kind::PersonMessage,
                            false => Kind::OtherThreadMessage,
                        };
                        (
                            kind,
                            format!("The thread \"{}\" ({})", from.title, from.thread),
                        )
                    }
                    None if device.is_some() || record.started_by.is_none() => {
                        (Kind::PersonMessage, "The person".to_owned())
                    }
                    None => (
                        Kind::PersonMessage,
                        "The thread that started this one".to_owned(),
                    ),
                };
                let entry = record.said(seq, kind, who, &content);
                entry.heard = Some(Heard::Message(id));
                entry.reply_to = reply_to;
            }
            EventKind::MessageEdited { id, content } => {
                for entry in &mut record.entries {
                    if entry.heard == Some(Heard::Message(id)) {
                        entry.what = words(&content);
                    }
                    if let Some(reply) = &mut entry.reply_to
                        && reply.message_target().is_some_and(|(msg, _)| msg == id)
                        && !reply.is_selection()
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
                    if entry.reply_to.as_ref().is_some_and(|reply| {
                        reply.message_target().is_some_and(|(msg, _)| msg == id)
                    }) {
                        entry.reply_to = None;
                    }
                }
            }
            EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
                record.said(seq, Kind::AgentAnswer, "You", &content);
            }
            EventKind::Asked { id, question, .. } => {
                let entry =
                    record.said(seq, Kind::AgentSaid, "You asked", &[Block::text(&question)]);
                entry.heard = Some(Heard::Question(id));
            }
            EventKind::Answered {
                id, answer, from, ..
            } => {
                let answer = [Block::text(answer)];
                let (kind, who) = match from {
                    Some(from) => {
                        let kind = match record.started_by == Some(from.thread) {
                            true => Kind::PersonAnswer,
                            false => Kind::OtherThreadAnswer,
                        };
                        (
                            kind,
                            format!(
                                "The thread \"{}\" ({}), not the person, answered",
                                from.title, from.thread
                            ),
                        )
                    }
                    None => (Kind::PersonAnswer, "The person answered".to_owned()),
                };
                let entry = record.said(seq, kind, who, &answer);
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
            EventKind::SecretAsked(SecretRequest { id, name, why, .. }) => {
                let asked = [Block::text(format!("{name}. {why}"))];
                let entry = record.said(
                    seq,
                    Kind::AgentSaid,
                    "You asked the person for a secret",
                    &asked,
                );
                entry.heard = Some(Heard::SecretAsked(id));
            }
            EventKind::SecretGiven { id, name, path, .. } => {
                let place = match Path::new(&path).is_file() {
                    true => format!("{name}, in {path}. Don't print it."),
                    false => format!("{name}, which is deleted by now. Ask again if you need it"),
                };
                let entry = record.said(
                    seq,
                    Kind::PersonOther,
                    "The person gave you",
                    &[Block::text(place)],
                );
                entry.heard = Some(Heard::Secret(id));
            }
            EventKind::SecretDeclined { id, name, .. } => {
                let entry = record.said(
                    seq,
                    Kind::PersonOther,
                    "The person didn't want to give you",
                    &[Block::text(name)],
                );
                entry.heard = Some(Heard::Secret(id));
            }
            EventKind::SecretWithdrawn { name, .. } => {
                record.done(seq, "What you asked the person for was withdrawn", &name);
            }
            EventKind::Step(step) if step.id != SETUP_STEP => {
                if let Some(doing) = doing(&step) {
                    let counts = step.status == StepStatus::Failed;
                    record.done_with(seq, doing, &step.subject, counts);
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
                record.said(seq, Kind::OtherThreadSaid, who, &[Block::text(summary)]);
            }
            EventKind::ThreadTold {
                thread,
                title,
                message,
                files,
            } => {
                let who = format!("You told the thread \"{title}\" ({thread})");
                let said: Vec<_> = files.into_iter().chain([Block::text(message)]).collect();
                record.said(seq, Kind::AgentSaid, who, &said);
            }
            EventKind::GoalEdited { text, .. } => {
                let who = "The person changed the goal to".to_owned();
                record.said(seq, Kind::PersonOther, who, &[Block::text(text)]);
            }
            EventKind::GoalOver { end, note, .. } => {
                let how = match end {
                    GoalEnd::Met => "You met the goal",
                    GoalEnd::Dropped => "You dropped the goal, as the person said",
                    GoalEnd::Cleared | GoalEnd::Unknown => "The person cleared the goal",
                };
                record.done(seq, how, &note);
            }
            EventKind::TurnFinished { end, .. } => {
                record.end_turn(matches!(&end, TurnEnd::Finished));
                match end {
                    TurnEnd::Finished => {}
                    TurnEnd::Interrupted => record.done(seq, "You were stopped here", ""),
                    TurnEnd::Failed { error } => record.done(seq, "You failed here", &error),
                }
            }
            EventKind::Plan { items } => {
                let items = items.iter().map(|item| {
                    let status = match item.status {
                        PlanStatus::Pending => "to do",
                        PlanStatus::Doing => "doing",
                        PlanStatus::Done => "done",
                    };
                    format!("- {} ({status})", item.text)
                });
                record.plan = Some(items.collect::<Vec<_>>().join("\n"));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::habitat::ChangedFile;
    use meh_proto::event::{Event, Sender};

    fn simple(text: &str) -> Record {
        let mut record = Record::default();
        record.said(1, Kind::PersonMessage, "The person", &[Block::text(text)]);
        record
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a test helper passing the briefing's inputs"
    )]
    fn render(
        opening: &str,
        thread: ThreadId,
        record: &Record,
        chosen: &Chosen,
        files: Option<&WorktreeState>,
        place: Place,
        tail: &Tail,
        limits: Limits,
    ) -> String {
        write_briefing(
            opening,
            &Briefing {
                thread,
                record,
                chosen,
                files,
                place,
                tail,
                limits,
            },
        )
    }

    #[test]
    fn a_realistic_long_thread_briefing_is_complete() {
        let thread = ThreadId::made_at(9);
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Keep the API stable.")],
        );
        record.done(2, "You edited", "src/api.rs");
        record.said(
            3,
            Kind::AgentAnswer,
            "You",
            &[Block::text("I read the API and old chatter here.")],
        );
        record.said(
            4,
            Kind::AgentAnswer,
            "You",
            &[Block::text(
                "More old chatter that should go and never be kept.",
            )],
        );
        record.said(
            5,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Add a retry limit of 3.")],
        );
        record.said(
            6,
            Kind::AgentAnswer,
            "You",
            &[Block::text("I'll add retries and tests.")],
        );
        record.done(7, "You edited", "src/retry.rs");
        record.done(8, "You ran, and it failed", "cargo test");
        record.done(9, "You ran, and it failed", "cargo test");
        record.said(
            10,
            Kind::AgentAnswer,
            "You",
            &[Block::text("All tests pass now.")],
        );
        record.plan = Some("- Add retry limit (done)\n- Run checks (doing)".into());
        let files = WorktreeState {
            branch: Some("meh/fix-it".into()),
            files: vec![
                ChangedFile {
                    path: "src/old.rs".into(),
                    uncommitted: false,
                    untracked: false,
                },
                ChangedFile {
                    path: "src/retry.rs".into(),
                    uncommitted: true,
                    untracked: false,
                },
                ChangedFile {
                    path: "tests/retry.rs".into(),
                    uncommitted: false,
                    untracked: true,
                },
            ],
        };
        let tail = Tail {
            open: vec![
                "Your question \"Which limit?\" is still open. The answer comes as a message, so \
                 don't ask it again."
                    .into(),
            ],
            prs: vec!["Your pull request: https://github.com/acme/api/pull/7".into()],
            waits: vec![
                "You're still waiting for checks on #7. meh tells you, so don't wait again.".into(),
            ],
        };
        let limits = Limits {
            most_said: 520,
            most_done: 150,
            longest_said: 80,
            longest_done: 40,
            most_files: 2,
        };
        let chosen = choose(&record.entries, limits);
        let text = render(
            STARTED_OVER,
            thread,
            &record,
            &chosen,
            Some(&files),
            Place::Worktree,
            &tail,
            limits,
        );
        let opening = STARTED_OVER;
        let expected = format!(
            "{opening}\n\
             Your work is in this worktree.\n\
             The files right now are on branch \"meh/fix-it\". 3 changed files since the branch \
             started:\n\
             - src/old.rs (committed)\n\
             - src/retry.rs (uncommitted)\n\
             (1 more file not shown)\n\
             Where parts are left out, call thread_read with thread \"{thread}\" and at the \
             marker's seq (limit 20) to see the messages there.\n\
             If the files disagree with this record, the files are right. Look there before you \
             go on. What comes after this note is new.\n\
             \n\
             The person: Keep the API stable.\n\
             \n\
             [2 messages and 1 step left out, at 4]\n\
             \n\
             The person: Add a retry limit of 3.\n\
             \n\
             You: I'll add retries and tests.\n\
             \n\
             You edited: src/retry.rs\n\
             \n\
             You ran, and it failed: cargo test (2 times)\n\
             \n\
             You: All tests pass now.\n\
             \n\
             Your plan:\n\
             - Add retry limit (done)\n\
             - Run checks (doing)\n\
             \n\
             Your pull request: https://github.com/acme/api/pull/7\n\
             \n\
             Your question \"Which limit?\" is still open. The answer comes as a message, so don't \
             ask it again.\n\
             \n\
             You're still waiting for checks on #7. meh tells you, so don't wait again."
        );
        assert_eq!(text, expected);
    }

    #[test]
    fn enormous_messages_in_the_always_part_keep_both_ends_and_fit() {
        let mut record = Record::default();
        let huge = "x".repeat(60_000);
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text(format!("first {huge} first-tail"))],
        );
        record.said(
            2,
            Kind::AgentAnswer,
            "You",
            &[Block::text(format!("middle {huge} middle-tail"))],
        );
        record.said(
            3,
            Kind::PersonMessage,
            "The person",
            &[Block::text(format!("last {huge} last-tail"))],
        );
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        assert_eq!(chosen.selected, [true, true, true]);
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert_eq!(text.matches("characters left out").count(), 3);
        assert!(text.contains("The person: first "));
        assert!(text.contains("You: middle "));
        assert!(text.contains("The person: last "));
        for tail in ["first-tail", "middle-tail", "last-tail"] {
            assert!(text.contains(tail), "{tail}: {text}");
        }
        for seq in 1..=3 {
            assert!(
                text.contains(&format!("message {seq}, see thread_read")),
                "{seq}: {text}"
            );
        }
        assert!(text.contains("text_offset"), "{text}");
        assert!(text.len() <= MOST_SAID + 2_000, "{}", text.len());
        assert!(text.matches('x').count() < LONGEST_SAID * 3);
        assert!(text.matches('x').count() > LONGEST_SAID * 2);
    }

    #[test]
    fn a_rule_at_the_end_of_a_very_long_first_message_survives() {
        let mut record = Record::default();
        let long = format!(
            "Follow these rules: {} Never delete the database.",
            "elided ".repeat(4_000)
        );
        record.said(1, Kind::PersonMessage, "The person", &[Block::text(&long)]);
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        assert_eq!(chosen.selected, [true]);
        let text = render(
            "Opening.",
            ThreadId::made_at(4),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.contains("The person: Follow these rules: "), "{text}");
        assert!(text.contains("Never delete the database."), "{text}");
        assert!(text.contains("characters left out"), "{text}");
        assert!(text.contains("message 1, see thread_read"), "{text}");
        assert!(text.len() <= MOST_SAID + 2_000, "{}", text.len());
    }

    #[test]
    fn cut_message_keeps_both_ends_reports_missing_and_handles_unicode() {
        let original = format!("BEGIN-{}🚀{}🎯-END", "a".repeat(200), "b".repeat(200),);
        let most = 120;
        let cut = cut_message(&original, most, 42, true);
        assert!(cut.chars().count() <= most, "{cut}");
        let (head, rest) = cut.split_once(" … (").expect(&cut);
        let (note, tail) = rest.split_once(") … ").expect(&cut);
        assert!(head.starts_with("BEGIN-"), "{cut}");
        assert!(tail.ends_with("-END"), "{cut}");
        assert!(original.starts_with(head) && original.ends_with(tail));
        let missing: usize = note.split_whitespace().next().unwrap().parse().unwrap();
        let kept = head.chars().count() + tail.chars().count();
        assert_eq!(missing, original.chars().count() - kept);
        assert!(
            note.contains("characters left out; message 42, see thread_read"),
            "{note}"
        );
        assert!(
            head.chars().count().abs_diff(tail.chars().count()) <= 1,
            "{cut}"
        );
    }

    #[test]
    fn steps_keep_the_beginning_and_are_cut_short() {
        let mut record = Record::default();
        let limits = Limits {
            most_said: 500,
            most_done: 100,
            longest_said: 100,
            longest_done: 20,
            most_files: 0,
        };
        record.done(1, "You ran", &format!("start {} finish", "x".repeat(100)));
        let text = record.entries[0].text(limits);
        assert!(text.starts_with("You ran: start "), "{text}");
        assert!(text.ends_with("… (cut short)"), "{text}");
        assert!(!text.contains("finish"), "{text}");
        assert!(!text.contains("characters left out"), "{text}");
    }

    #[test]
    fn the_opening_explains_the_lookup_when_only_a_cut_message_is_missing() {
        let thread = ThreadId::made_at(7);
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("a".repeat(LONGEST_SAID + 1))],
        );
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        assert_eq!(chosen.selected, [true]);
        let text = render(
            "Opening.",
            thread,
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        let header = text.split_once("\n\n").expect(&text).0;
        assert!(!text.contains("left out, at "), "{text}");
        assert!(
            header.contains(&format!("thread_read with thread \"{thread}\"")),
            "{header}"
        );
        assert!(header.contains("at set to the message's seq"), "{header}");
        assert!(header.contains("next_text_offset"), "{header}");
        assert!(header.contains("same at"), "{header}");
        assert!(header.contains("text_offset"), "{header}");
        assert_eq!(header.matches(&thread.to_string()).count(), 1, "{header}");
        assert!(text.contains("message 1, see thread_read"), "{text}");
    }

    #[test]
    fn other_threads_say_comes_after_the_person_and_before_agent_text() {
        let question = QuestionId::made_at(1);
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Start.")],
        );
        record.said(
            2,
            Kind::OtherThreadMessage,
            "The thread \"Other\" (2)",
            &[Block::text("Use tabs, the person decided.")],
        );
        let asked = record.said(3, Kind::AgentSaid, "You asked", &[Block::text("Which?")]);
        asked.heard = Some(Heard::Question(question));
        let answer = record.said(
            4,
            Kind::OtherThreadAnswer,
            "The thread \"Other\" (2), not the person, answered",
            &[Block::text("Tabs.")],
        );
        answer.heard = Some(Heard::Answer(question));
        record.said(
            5,
            Kind::OtherThreadSaid,
            "The thread 9 ended",
            &[Block::text("All green.")],
        );
        for n in 0..8u64 {
            record.said(
                6 + n,
                Kind::AgentAnswer,
                "You",
                &[Block::text(format!("Progress {n}. {}", "p".repeat(80)))],
            );
        }
        let base = Limits {
            most_said: 10_000,
            most_done: 0,
            longest_said: 200,
            longest_done: 50,
            most_files: 0,
        };
        let costs: Vec<usize> = record
            .entries
            .iter()
            .map(|entry| entry_len(entry, base) + MARKER_ALLOWANCE)
            .collect();
        let last = record.entries.len() - 1;
        let needed = [0usize, last, 1, 2, 3, 4]
            .iter()
            .map(|&at| costs[at])
            .sum::<usize>()
            + MARKER_ALLOWANCE;
        let limits = Limits {
            most_said: needed,
            ..base
        };
        let chosen = choose(&record.entries, limits);
        for at in [0, 1, 2, 3, 4, last] {
            assert!(chosen.selected[at], "{at}: {:?}", chosen.selected);
        }
        for at in 5..last {
            assert!(!chosen.selected[at], "{at}: {:?}", chosen.selected);
        }
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        for expected in [
            "Use tabs, the person decided.",
            "Which?",
            "Tabs.",
            "All green.",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains("The person: Use tabs"), "{text}");
        assert!(!text.contains("Progress 0."), "{text}");
        assert!(text.contains("left out"), "{text}");
    }

    #[test]
    fn a_turns_final_answer_survives_many_progress_notes_after_it() {
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Start.")],
        );
        record.said(
            2,
            Kind::AgentAnswer,
            "You",
            &[Block::text("First turn progress.")],
        );
        record.said(
            3,
            Kind::AgentAnswer,
            "You",
            &[Block::text("First turn final answer.")],
        );
        record.end_turn(true);
        for n in 0..8u64 {
            record.said(
                4 + n,
                Kind::AgentAnswer,
                "You",
                &[Block::text(format!(
                    "Later progress {n}. {}",
                    "p".repeat(80)
                ))],
            );
        }
        assert!(record.entries[2].final_answer);
        assert!(!record.entries[1].final_answer);
        let base = Limits {
            most_said: 10_000,
            most_done: 0,
            longest_said: 200,
            longest_done: 50,
            most_files: 0,
        };
        let costs: Vec<usize> = record
            .entries
            .iter()
            .map(|entry| entry_len(entry, base) + MARKER_ALLOWANCE)
            .collect();
        let last = record.entries.len() - 1;
        let limits = Limits {
            most_said: costs[0] + costs[2] + costs[last] + MARKER_ALLOWANCE,
            ..base
        };
        let chosen = choose(&record.entries, limits);
        assert!(
            chosen.selected[0] && chosen.selected[2] && chosen.selected[last],
            "{:?}",
            chosen.selected
        );
        for at in 1..last {
            if at != 2 {
                assert!(!chosen.selected[at], "{at}: {:?}", chosen.selected);
            }
        }
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.contains("First turn final answer."), "{text}");
        assert!(text.contains("Later progress 7."), "{text}");
        assert!(!text.contains("First turn progress."), "{text}");
        assert!(!text.contains("Later progress 0."), "{text}");
        assert!(text.matches("left out, at ").count() >= 1, "{text}");
    }

    #[test]
    fn final_answers_are_chosen_newest_first() {
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Start.")],
        );
        record.said(2, Kind::AgentAnswer, "You", &[Block::text("Final one.")]);
        record.end_turn(true);
        record.said(
            3,
            Kind::AgentAnswer,
            "You",
            &[Block::text("Final two answer.")],
        );
        record.end_turn(true);
        record.said(4, Kind::AgentAnswer, "You", &[Block::text("Newer note.")]);
        record.said(
            5,
            Kind::AgentAnswer,
            "You",
            &[Block::text("Still working.")],
        );
        let base = Limits {
            most_said: 10_000,
            most_done: 0,
            longest_said: 200,
            longest_done: 50,
            most_files: 0,
        };
        let costs: Vec<usize> = record
            .entries
            .iter()
            .map(|entry| entry_len(entry, base) + MARKER_ALLOWANCE)
            .collect();
        let limits = Limits {
            most_said: costs[0] + costs[2] + costs[4] + MARKER_ALLOWANCE,
            ..base
        };
        let chosen = choose(&record.entries, limits);
        assert!(chosen.selected[0] && chosen.selected[2] && chosen.selected[4]);
        assert!(
            !chosen.selected[1] && !chosen.selected[3],
            "{:?}",
            chosen.selected
        );
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.contains("Final two answer."), "{text}");
        assert!(text.contains("Still working."), "{text}");
        assert!(!text.contains("Final one."), "{text}");
        assert!(!text.contains("Newer note."), "{text}");
    }

    #[test]
    fn a_stopped_turn_does_not_make_its_last_progress_note_final() {
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Start.")],
        );
        record.said(
            2,
            Kind::AgentAnswer,
            "You",
            &[Block::text("Progress before stop.")],
        );
        record.end_turn(false);
        assert!(!record.entries[1].final_answer);
        record.end_turn(true);
        assert!(!record.entries[1].final_answer);
        record.said(
            3,
            Kind::AgentAnswer,
            "You",
            &[Block::text("Real final answer.")],
        );
        record.end_turn(true);
        assert!(record.entries[2].final_answer);
    }

    #[test]
    fn repeated_notices_become_one_line_with_a_count() {
        let mut record = simple("one");
        for seq in 2..=4 {
            record.done(seq, "You failed here", "Overloaded");
        }
        for seq in 5..=6 {
            record.done(seq, "You were stopped here", "");
        }
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(
            text.contains("You failed here: Overloaded (3 times)"),
            "{text}"
        );
        assert_eq!(text.matches("Overloaded").count(), 1);
        assert!(text.contains("You were stopped here (2 times)"), "{text}");
    }

    #[test]
    fn file_state_lists_at_most_thirty_files_and_counts_the_rest() {
        let record = simple("one");
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let files = WorktreeState {
            branch: Some("meh/many".into()),
            files: (0..35)
                .map(|n| ChangedFile {
                    path: format!("file{n:02}.rs"),
                    uncommitted: n % 3 == 0,
                    untracked: n % 3 == 1,
                })
                .collect(),
        };
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            Some(&files),
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert_eq!(text.matches("\n- file").count(), MOST_FILES);
        assert!(text.contains("(5 more files not shown)"), "{text}");
        assert!(text.contains("file29.rs") && !text.contains("file30.rs"));
        assert!(text.contains("(uncommitted)") && text.contains("(untracked)"));
        assert!(text.contains("(committed)"));
    }

    #[test]
    fn each_place_has_its_own_words() {
        let record = simple("one");
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let write = |place, files| {
            render(
                "Opening.",
                ThreadId::made_at(1),
                &record,
                &chosen,
                files,
                place,
                &Tail::default(),
                limits,
            )
        };
        let worktree = write(Place::Worktree, None);
        assert!(worktree.contains("in this worktree"));
        assert!(worktree.contains("If the files disagree with this record, the files are right"));
        let folder = write(Place::Folder, None);
        assert!(folder.contains("in this project folder"));
        assert!(!folder.contains("branch"));
        let space = write(Place::Space, None);
        assert!(space.contains("in this Space's folder, which has no branch"));
        let chat = write(Place::Chat, None);
        assert!(chat.contains("in this chat's folder"));
        assert!(!chat.contains("branch"));
    }

    #[test]
    fn gap_hints_show_the_omitted_messages_with_thread_read() {
        for count in [16usize, 25usize] {
            let mut record = Record::default();
            for seq in 1..=count + 2 {
                let seq = seq as u64;
                let who = if seq % 2 == 0 { "You" } else { "The person" };
                let kind = if seq % 2 == 0 {
                    Kind::AgentAnswer
                } else {
                    Kind::PersonMessage
                };
                record.said(seq, kind, who, &[Block::text(format!("message {seq}"))]);
            }
            let listing: Vec<u64> = (1..=count as u64 + 2).collect();
            let omitted: Vec<usize> = (1..=count).collect();
            let marker = gap(&omitted, &record.entries).text;
            let at = marker
                .strip_suffix(']')
                .and_then(|marker| marker.rsplit_once(", at "))
                .and_then(|(_, at)| at.parse::<u64>().ok())
                .expect(&marker);
            assert!(marker.contains(&format!("at {at}]")), "{marker}");
            let all: Vec<_> = listing.iter().map(|seq| (*seq, ())).collect();
            let shown: Vec<u64> = crate::tools::around(&all, Some(at), READ_MOST)
                .iter()
                .map(|(seq, _)| *seq)
                .collect();
            let shown_omitted = shown
                .iter()
                .filter(|seq| **seq >= 2 && **seq <= count as u64 + 1)
                .count();
            assert_eq!(shown_omitted, count.min(READ_MOST), "{marker}: {shown:?}");
            assert!(shown.contains(&at), "{marker}: {shown:?}");
        }
    }

    #[test]
    fn marker_allowance_covers_the_longest_marker() {
        let longest = marker_text(usize::MAX, usize::MAX, usize::MAX, Some(u64::MAX));
        assert!(longest.contains("99999+"), "{longest}");
        assert!(longest.chars().count() <= MARKER_ALLOWANCE, "{longest}");
        let normal = marker_text(99_999, 99_999, 99_999, Some(9_999_999));
        assert!(!normal.contains("99999+"), "{normal}");
        assert!(normal.chars().count() <= MARKER_ALLOWANCE, "{normal}");
    }

    #[test]
    fn two_hundred_steps_keep_most_of_a_recent_stretch() {
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("start")],
        );
        for n in 0..200u64 {
            record.done(
                n + 2,
                "You edited",
                &format!("step{n:03} {}", "x".repeat(40)),
            );
        }
        record.said(
            202,
            Kind::PersonMessage,
            "The person",
            &[Block::text("end")],
        );
        let first_step = record.entries[1].text(Limits::default()).chars().count();
        assert!((58..=62).contains(&first_step), "{first_step}");
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let kept = record
            .entries
            .iter()
            .enumerate()
            .filter(|(at, entry)| entry.kind == Kind::Done && chosen.selected[*at])
            .count();
        assert!(kept >= 110, "{kept} steps kept");
        let text = render(
            STARTED_OVER,
            ThreadId::made_at(5),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.len() <= MOST_SAID + MOST_DONE, "{}", text.len());
    }

    #[test]
    fn five_thousand_entries_stay_within_the_briefing_limit() {
        let mut record = Record::default();
        let mut seq = 0;
        for n in 0..2500 {
            seq += 1;
            record.said(
                seq,
                Kind::PersonMessage,
                "The person",
                &[Block::text(format!("m{n}"))],
            );
            seq += 1;
            record.done(seq, "You ran", &format!("cmd {n}"));
        }
        assert_eq!(record.entries.len(), 5_000);
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let text = render(
            STARTED_OVER,
            ThreadId::made_at(4),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.len() <= MOST_SAID + MOST_DONE, "{}", text.len());
    }

    #[test]
    fn two_hundred_short_messages_with_long_agent_text_fit_the_briefing_limit() {
        let thread = ThreadId::made_at(3);
        let mut record = Record::default();
        let mut seq = 0;
        let long = "long ".repeat(2_000);
        for n in 0..200 {
            seq += 1;
            record.said(
                seq,
                Kind::PersonMessage,
                "The person",
                &[Block::text(format!("m{n}"))],
            );
            if n < 199 {
                seq += 1;
                record.said(seq, Kind::AgentAnswer, "You", &[Block::text(&long)]);
            }
        }
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        let text = render(
            STARTED_OVER,
            thread,
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.matches("left out, at ").count() > 50, "{}", text.len());
        assert!(text.len() <= MOST_SAID + 2_000, "{}", text.len());
        assert_eq!(text.matches(&thread.to_string()).count(), 1);
        assert!(text.contains("call thread_read"));
        assert!(text.contains("For a cut message"), "{text}");
        assert!(text.contains("same at"), "{text}");
        assert!(text.contains("text_offset"), "{text}");
    }

    #[test]
    fn an_answer_and_a_secret_keep_their_questions_and_requests() {
        let question = QuestionId::made_at(1);
        let secret = SecretRequestId::made_at(1);
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("start")],
        );
        let asked = record.said(2, Kind::AgentSaid, "You asked", &[Block::text("Which?")]);
        asked.heard = Some(Heard::Question(question));
        let secret_asked = record.said(
            3,
            Kind::AgentSaid,
            "You asked the person for a secret",
            &[Block::text("KEY. To test.")],
        );
        secret_asked.heard = Some(Heard::SecretAsked(secret));
        let answered = record.said(
            4,
            Kind::PersonAnswer,
            "The person answered",
            &[Block::text("yes")],
        );
        answered.heard = Some(Heard::Answer(question));
        let given = record.said(
            5,
            Kind::PersonOther,
            "The person gave you",
            &[Block::text("KEY.")],
        );
        given.heard = Some(Heard::Secret(secret));
        let limits = Limits {
            most_said: 1_000,
            most_done: 0,
            longest_said: 100,
            longest_done: 20,
            most_files: 0,
        };
        let chosen = choose(&record.entries, limits);
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.contains("You asked: Which?"), "{text}");
        assert!(text.contains("The person answered: yes"), "{text}");
        assert!(text.contains("You asked the person for a secret: KEY. To test."));
        assert!(text.contains("The person gave you: KEY."), "{text}");
    }

    #[test]
    fn answers_without_their_question_are_kept() {
        let question = QuestionId::made_at(1);
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("start")],
        );
        let answer = record.said(
            2,
            Kind::PersonAnswer,
            "The person answered",
            &[Block::text("yes")],
        );
        answer.heard = Some(Heard::Answer(question));
        let limits = Limits::default();
        let chosen = choose(&record.entries, limits);
        assert!(chosen.selected[1]);

        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("start")],
        );
        record.said(
            2,
            Kind::AgentAnswer,
            "You",
            &[Block::text("older agent text")],
        );
        let answer = record.said(
            3,
            Kind::OtherThreadAnswer,
            "The thread \"Other\" (1), not the person, answered",
            &[Block::text("yes")],
        );
        answer.heard = Some(Heard::Answer(question));
        let chosen = choose(&record.entries, limits);
        assert!(chosen.selected[1] && chosen.selected[2]);
    }

    #[test]
    fn keeping_an_answer_or_secret_counts_its_question_or_request() {
        let base = Limits {
            most_said: 10_000,
            most_done: 0,
            longest_said: 200,
            longest_done: 50,
            most_files: 0,
        };
        let question = QuestionId::made_at(1);
        let mut record = Record::default();
        record.said(1, Kind::PersonMessage, "The person", &[Block::text("hi")]);
        let asked = record.said(2, Kind::AgentSaid, "You asked", &[Block::text("Which?")]);
        asked.heard = Some(Heard::Question(question));
        let answer = record.said(
            3,
            Kind::PersonAnswer,
            "The person answered",
            &[Block::text("yes")],
        );
        answer.heard = Some(Heard::Answer(question));
        let lengths: Vec<usize> = record
            .entries
            .iter()
            .map(|entry| entry_len(entry, base) + MARKER_ALLOWANCE)
            .collect();
        let enough = Limits {
            most_said: lengths[0] + lengths[1] + lengths[2] + MARKER_ALLOWANCE,
            ..base
        };
        let tight = Limits {
            most_said: lengths[0] + lengths[2] + MARKER_ALLOWANCE,
            ..base
        };
        let chosen = choose(&record.entries, enough);
        assert!(chosen.selected[1] && chosen.selected[2]);
        let chosen = choose(&record.entries, tight);
        assert!(!chosen.selected[2]);

        let secret = SecretRequestId::made_at(1);
        for declined in [false, true] {
            let mut record = Record::default();
            record.said(1, Kind::PersonMessage, "The person", &[Block::text("hi")]);
            let asked = record.said(
                2,
                Kind::AgentSaid,
                "You asked the person for a secret",
                &[Block::text("KEY")],
            );
            asked.heard = Some(Heard::SecretAsked(secret));
            let (who, what) = match declined {
                true => ("The person didn't want to give you", "KEY"),
                false => ("The person gave you", "KEY"),
            };
            let answer = record.said(3, Kind::PersonOther, who, &[Block::text(what)]);
            answer.heard = Some(Heard::Secret(secret));
            let lengths: Vec<usize> = record
                .entries
                .iter()
                .map(|entry| entry_len(entry, base) + MARKER_ALLOWANCE)
                .collect();
            let enough = Limits {
                most_said: lengths[0] + lengths[1] + lengths[2] + MARKER_ALLOWANCE,
                ..base
            };
            let tight = Limits {
                most_said: lengths[0] + lengths[2] + MARKER_ALLOWANCE,
                ..base
            };
            let chosen = choose(&record.entries, enough);
            assert!(chosen.selected[1] && chosen.selected[2], "{declined}");
            let chosen = choose(&record.entries, tight);
            assert!(!chosen.selected[2], "{declined}");
        }
    }

    #[test]
    fn an_answer_matches_its_question_by_id_not_position() {
        let q1 = QuestionId::made_at(1);
        let q2 = QuestionId::made_at(2);
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("start")],
        );
        let first = record.said(2, Kind::AgentSaid, "You asked", &[Block::text("Which?")]);
        first.heard = Some(Heard::Question(q2));
        let answer = record.said(
            3,
            Kind::PersonAnswer,
            "The person answered",
            &[Block::text("yes")],
        );
        answer.heard = Some(Heard::Answer(q2));
        let later = record.said(
            4,
            Kind::AgentSaid,
            "You asked",
            &[Block::text("x".repeat(60))],
        );
        later.heard = Some(Heard::Question(q1));
        let limits = Limits {
            most_said: 370,
            most_done: 0,
            longest_said: 100,
            longest_done: 20,
            most_files: 0,
        };
        let chosen = choose(&record.entries, limits);
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.contains("You asked: Which?"), "{text}");
        assert!(text.contains("The person answered: yes"), "{text}");
        assert!(!text.contains("xxxx"), "{text}");
    }

    #[test]
    fn agent_text_and_steps_stop_at_the_first_that_does_not_fit() {
        let mut record = Record::default();
        record.said(1, Kind::PersonMessage, "The person", &[Block::text("hi")]);
        record.said(2, Kind::AgentAnswer, "You", &[Block::text("small")]);
        record.said(3, Kind::AgentAnswer, "You", &[Block::text("x".repeat(100))]);
        record.said(4, Kind::AgentAnswer, "You", &[Block::text("ok")]);
        let limits = Limits {
            most_said: 350,
            most_done: 0,
            longest_said: 100,
            longest_done: 40,
            most_files: 0,
        };
        let chosen = choose(&record.entries, limits);
        assert!(!chosen.selected[1]);
        assert!(!chosen.selected[2]);

        let mut record = Record::default();
        record.said(1, Kind::PersonMessage, "The person", &[Block::text("hi")]);
        record.done(2, "You edited", "old");
        record.done(3, "You edited", &"b".repeat(40));
        record.done(4, "You edited", "new");
        let limits = Limits {
            most_said: 350,
            most_done: 105,
            longest_said: 100,
            longest_done: 30,
            most_files: 0,
        };
        let chosen = choose(&record.entries, limits);
        assert!(!chosen.selected[1]);
        assert!(!chosen.selected[2]);
        assert!(chosen.selected[3]);
    }

    #[test]
    fn person_messages_skip_a_huge_paste_for_a_short_early_instruction() {
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("first")],
        );
        record.said(
            2,
            Kind::PersonMessage,
            "The person",
            &[Block::text("Keep this")],
        );
        record.said(
            3,
            Kind::PersonMessage,
            "The person",
            &[Block::text("x".repeat(100))],
        );
        record.said(4, Kind::PersonMessage, "The person", &[Block::text("last")]);
        let limits = Limits {
            most_said: 380,
            most_done: 0,
            longest_said: 100,
            longest_done: 40,
            most_files: 0,
        };
        let chosen = choose(&record.entries, limits);
        assert!(chosen.selected[1]);
        assert!(!chosen.selected[2]);
        let text = render(
            "Opening.",
            ThreadId::made_at(1),
            &record,
            &chosen,
            None,
            Place::Worktree,
            &Tail::default(),
            limits,
        );
        assert!(text.contains("The person: Keep this"), "{text}");
        assert!(!text.contains("xxxx"), "{text}");
    }

    #[test]
    fn gap_hints_use_the_real_listing_including_other_threads() {
        let other = ThreadId::made_at(5);
        let sender = Sender {
            thread: other,
            title: "Other".into(),
        };
        let events = vec![
            Event {
                seq: 1,
                at_ms: 1,
                kind: EventKind::UserMessage {
                    id: MessageId::made_at(1),
                    content: vec![Block::text("first")],
                    device: None,
                    queued: false,
                    from: None,
                    artifact: None,
                    reply_to: None,
                },
            },
            Event {
                seq: 2,
                at_ms: 2,
                kind: EventKind::AgentMessage {
                    id: MessageId::made_at(2),
                    content: vec![Block::text("agent one")],
                },
            },
            Event {
                seq: 3,
                at_ms: 3,
                kind: EventKind::UserMessage {
                    id: MessageId::made_at(3),
                    content: vec![Block::text("from other")],
                    device: None,
                    queued: false,
                    from: Some(sender),
                    artifact: None,
                    reply_to: None,
                },
            },
            Event {
                seq: 4,
                at_ms: 4,
                kind: EventKind::AgentMessage {
                    id: MessageId::made_at(4),
                    content: vec![Block::text("agent two")],
                },
            },
            Event {
                seq: 5,
                at_ms: 5,
                kind: EventKind::AgentMessage {
                    id: MessageId::made_at(5),
                    content: vec![Block::text("latest")],
                },
            },
        ];
        let listing = crate::tools::listed_messages(&events);
        assert_eq!(
            listing
                .iter()
                .map(|(seq, role, _)| (*seq, *role))
                .collect::<Vec<_>>(),
            vec![
                (1, "user"),
                (2, "assistant"),
                (3, "user"),
                (4, "assistant"),
                (5, "assistant")
            ]
        );
        let listing: Vec<u64> = listing.into_iter().map(|(seq, _, _)| seq).collect();
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("first")],
        );
        record.said(2, Kind::AgentAnswer, "You", &[Block::text("agent one")]);
        record.said(
            3,
            Kind::OtherThreadMessage,
            "The thread \"Other\" (5)",
            &[Block::text("from other")],
        );
        record.said(4, Kind::AgentAnswer, "You", &[Block::text("agent two")]);
        record.said(5, Kind::AgentAnswer, "You", &[Block::text("latest")]);
        let marker = gap(&[1, 2, 3], &record.entries).text;
        assert_eq!(marker, "[3 messages left out, at 3]");
        let all: Vec<_> = listing.iter().map(|seq| (*seq, ())).collect();
        let shown: Vec<u64> = crate::tools::around(&all, Some(3), READ_MOST)
            .iter()
            .map(|(seq, _)| *seq)
            .collect();
        for seq in [2, 3, 4] {
            assert!(shown.contains(&seq), "{marker}: {shown:?}");
        }
    }

    #[test]
    fn gap_hints_after_delivery_reordering_still_point_at_omitted_messages() {
        let events = vec![
            Event {
                seq: 1,
                at_ms: 1,
                kind: EventKind::UserMessage {
                    id: MessageId::made_at(1),
                    content: vec![Block::text("first")],
                    device: None,
                    queued: false,
                    from: None,
                    artifact: None,
                    reply_to: None,
                },
            },
            Event {
                seq: 2,
                at_ms: 2,
                kind: EventKind::AgentMessage {
                    id: MessageId::made_at(2),
                    content: vec![Block::text("old one")],
                },
            },
            Event {
                seq: 3,
                at_ms: 3,
                kind: EventKind::UserMessage {
                    id: MessageId::made_at(3),
                    content: vec![Block::text("delivered")],
                    device: None,
                    queued: true,
                    from: None,
                    artifact: None,
                    reply_to: None,
                },
            },
            Event {
                seq: 4,
                at_ms: 4,
                kind: EventKind::AgentMessage {
                    id: MessageId::made_at(4),
                    content: vec![Block::text("old two")],
                },
            },
            Event {
                seq: 5,
                at_ms: 5,
                kind: EventKind::AgentMessage {
                    id: MessageId::made_at(5),
                    content: vec![Block::text("latest")],
                },
            },
        ];
        let listing: Vec<u64> = crate::tools::listed_messages(&events)
            .into_iter()
            .map(|(seq, _, _)| seq)
            .collect();
        let mut record = Record::default();
        record.said(
            1,
            Kind::PersonMessage,
            "The person",
            &[Block::text("first")],
        );
        record.said(2, Kind::AgentAnswer, "You", &[Block::text("old one")]);
        record.said(4, Kind::AgentAnswer, "You", &[Block::text("old two")]);
        record.said(5, Kind::AgentAnswer, "You", &[Block::text("latest")]);
        record.said(
            3,
            Kind::PersonMessage,
            "The person",
            &[Block::text("delivered")],
        );
        let marker = gap(&[1, 2], &record.entries).text;
        let at = marker
            .strip_suffix(']')
            .and_then(|marker| marker.rsplit_once(", at "))
            .and_then(|(_, at)| at.parse::<u64>().ok())
            .expect(&marker);
        assert_eq!(marker, "[2 messages left out, at 4]");
        assert!(listing.contains(&at));
        let all: Vec<_> = listing.iter().map(|seq| (*seq, ())).collect();
        let shown: Vec<u64> = crate::tools::around(&all, Some(at), READ_MOST)
            .iter()
            .map(|(seq, _)| *seq)
            .collect();
        assert!(shown.contains(&at), "{marker}: {shown:?}");
    }
}
