use super::{
    Actor,
    words::MAY_BE_KNOWN,
    writing::{didnt_get, failed},
};
use crate::{
    adapter::new_uuid,
    files::as_paths,
    notes::note,
    runner::{CloseOutcome, GivenBack, NotSent},
    store::{
        Change, Local, StoreError,
        inbox::{Body, Id, Item, ItemChange, NewItem, PAST, past},
    },
    worker::{Result, Update, WorkerError},
};
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    gist, goal,
    id::MessageId,
    thread::WaitsForYou,
};
use meh_thread::NOBODY_ASKED;
use std::time::Duration;
use tokio::time::timeout;
use tracing::Instrument;

pub(in crate::worker) const MOST_NOTED: usize = 200_000;
const BRINGS_COMMITS_WITHIN: Duration = Duration::from_secs(60);
const MESSAGE_MAY_BE_KNOWN: &str =
    "You may already have had this message. Look before you do it again.";

pub(super) struct Going {
    said: Vec<Item>,
    along: Vec<Item>,
    back: Vec<String>,
    left_out: Vec<EventKind>,
    are_messages: bool,
}

impl Going {
    fn new(items: Vec<Item>, is_mid_turn: bool) -> Self {
        let are_messages = is_mid_turn || items.iter().any(Item::is_message);
        let (said, along) = items.into_iter().partition(|item| match are_messages {
            true => item.is_message(),
            false => item.starts,
        });
        Self {
            said,
            along,
            back: vec![],
            left_out: vec![],
            are_messages,
        }
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        self.said.iter().chain(&self.along)
    }

    pub(super) fn said(&self) -> &[Item] {
        &self.said
    }

    fn ids(&self) -> Vec<String> {
        self.items().map(|item| item.id.clone()).collect()
    }

    fn put_back(&mut self, items: &[Item]) {
        self.back.extend(items.iter().map(|item| item.id.clone()));
    }

    fn make_smaller(&mut self, why: &str) -> bool {
        if !self.along.is_empty() && !self.said.is_empty() {
            let along = std::mem::take(&mut self.along);
            self.put_back(&along);
            return true;
        }
        if self.said.len() > 1 {
            let later = self.said.split_off(self.said.len().div_ceil(2));
            self.put_back(&later);
            return true;
        }
        let Some(Body::Message { content, .. }) = self.said.first_mut().map(|item| &mut item.body)
        else {
            return false;
        };
        let Some(longest) = take_longest(content) else {
            return false;
        };
        self.left_out.push(didnt_get(&name_of(&longest), why));
        true
    }

    fn back(&mut self) -> Option<ItemChange> {
        let ids = std::mem::take(&mut self.back);
        let is_doubtful = false;
        (!ids.is_empty()).then_some(ItemChange::TheseComeBack { ids, is_doubtful })
    }

    pub(super) fn carries_on(&self) -> bool {
        self.items().any(Item::goes_on)
    }
}

pub(super) fn wasnt_taken(handover: &str) -> Change {
    let comes_back = ItemChange::ComeBack {
        handover: handover.to_owned(),
        is_doubtful: false,
    };
    Change {
        items: vec![comes_back, ItemChange::WithdrawAll(PAST)],
        ..Change::default()
    }
}

pub(super) fn delivered(items: &[Item]) -> Option<EventKind> {
    let (mut messages, mut answers) = (vec![], vec![]);
    for item in items {
        match &item.body {
            Body::Message {
                message,
                queued: true,
                ..
            } => messages.push(*message),
            Body::Answer {
                question,
                queued: true,
                ..
            } => answers.push(*question),
            Body::Note { answers: old, .. } => answers.extend(old.iter().copied()),
            Body::Message { queued: false, .. }
            | Body::Answer { queued: false, .. }
            | Body::Secret { .. }
            | Body::Over { .. }
            | Body::WaitOver { .. }
            | Body::WaitCancelled { .. }
            | Body::Goal { .. }
            | Body::PullRequest(_)
            | Body::GoOn { .. }
            | Body::Lost { .. }
            | Body::Setup { .. }
            | Body::Emptied
            | Body::App { .. }
            | Body::Past { .. } => {}
        }
    }
    let has_any = !messages.is_empty() || !answers.is_empty();
    has_any.then_some(EventKind::Delivered { messages, answers })
}

impl Actor {
    pub(super) fn is_put_off(&self) -> bool {
        self.summary.pause().is_some() || self.summary.sign_in.is_some()
    }

    pub(super) async fn start(&mut self, items: Vec<Item>, counts: bool) {
        self.stop_cleaning().await;
        if self.local.removed || self.habitat().is_away() {
            return self.unpack();
        }
        if self.unsaved.is_some() || self.begin_setup() {
            return;
        }
        if !self.summary.as_stored().running
            && let Some(when) = self.makes_way()
        {
            match self.close_agent(when).await {
                CloseOutcome::Busy => {}
                CloseOutcome::Closed | CloseOutcome::NotFound => {
                    self.catch_up().await;
                    if !self.summary.as_stored().running && self.unsaved.is_none() {
                        self.leave_agent(Change::default());
                    }
                    return self.look_soon(false);
                }
            }
        }
        let going = Going::new(items, false);
        if self.process.is_gone() {
            return self.start_agent(&going);
        }
        self.start_turn(going, counts).await;
    }

    fn hand(&mut self, mut change: Change, ids: Vec<String>, handover: &str) -> bool {
        change.items.push(ItemChange::Hand {
            ids,
            handover: handover.to_owned(),
        });
        let Err(error) = self.commit(change) else {
            return true;
        };
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't note what an agent is told");
        self.out_of_room |= matches!(error, WorkerError::Store(StoreError::Full));
        self.has_missed_news = true;
        false
    }

    async fn brings_what_finished(&mut self, going: &Going) {
        for item in going.items() {
            let Body::Over { finished, .. } = &item.body else {
                continue;
            };
            let brings = self.shared.brings_commits(finished.thread, self.thread);
            let why = match timeout(BRINGS_COMMITS_WITHIN, brings).await {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => error.to_string(),
                Err(late) => late.to_string(),
            };
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                "exception.message" = why,
                "couldn't bring a subthread's commits"
            );
        }
    }

    pub(super) async fn steer(&mut self, items: Vec<Item>) {
        let going = Going::new(items, true);
        let handover = new_uuid();
        let mut local = self.next_local();
        local.withdraws = self.would_withdraw(&going, &handover);
        let change = Change {
            local: Some(local),
            ..Change::default()
        };
        if !self.hand(change, going.ids(), &handover) {
            return;
        }
        self.brings_what_finished(&going).await;
        let content = self.content_of(&going, 0);
        let Some(session) = self.process.session() else {
            return;
        };
        let sent = match &content {
            Ok(content) => session.steer(&handover, content).await,
            Err(error) => Err(NotSent::Refused(error.to_string())),
        };
        let change = match sent {
            Ok(()) => {
                self.traced.told(&content.unwrap_or_default());
                let mut local = self.next_local();
                local.hold.next_turn_is_free = false;
                Change {
                    local: Some(local),
                    ..Change::default()
                }
            }
            Err(NotSent::Unsure) => return,
            Err(_) => Change {
                items: vec![ItemChange::ComeBack {
                    handover,
                    is_doubtful: false,
                }],
                ..Change::default()
            },
        };
        self.happened(change);
    }

    pub(super) async fn gets_back(&mut self, message: MessageId) -> Result<()> {
        let store = &self.shared.store;
        let handover = store.with(|store| store.handover_of(self.thread, message))?;
        let began_its_turn = |handover: &String| self.local.began_with.as_ref() == Some(handover);
        let handover = handover.filter(|handover| !began_its_turn(handover));
        let Some((handover, session)) = handover.zip(self.process.session()) else {
            return Ok(());
        };
        if session.give_back(&handover).await != Ok(GivenBack::Back) {
            return Ok(());
        }
        self.commit(Change {
            items: vec![ItemChange::ComeBack {
                handover,
                is_doubtful: false,
            }],
            ..Change::default()
        })
    }

    async fn start_turn(&mut self, going: Going, is_counted: bool) {
        let content = self.content_of(&going, 0).unwrap_or_default();
        self.begin_trace(&content);
        let span = self.traced.span();
        self.launch_and_send(going, is_counted)
            .instrument(span)
            .await;
    }

    async fn launch_and_send(&mut self, mut going: Going, is_counted: bool) {
        let before = self.next_local();
        let mut local = before.clone();
        let fresh = self.process.fresh();
        if let Some(fresh) = fresh {
            if fresh.starts_over || local.is_new_session {
                local.leave_session();
            }
            if fresh.starts_over {
                (local.starts_over, local.titled) = (true, true);
            }
            self.process.is_told_the_first(local.counted.clone());
        }
        let is_new = local.session.is_none();
        let so_far = is_new.then(|| self.so_far(&going)).transpose();
        let so_far = match so_far {
            Ok(so_far) => so_far.flatten(),
            Err(error) => {
                self.leave_the_new_one();
                return self.couldnt_start(&error.to_string());
            }
        };
        let handover = new_uuid();
        local.wakes += u32::from(is_counted);
        if !self.hand_the_first(&mut local, &going, so_far.is_some(), &handover) {
            if is_new {
                self.leave_the_new_one();
            }
            return;
        }
        self.brings_what_finished(&going).await;
        let choice = self.summary.choice.clone();
        let sent = loop {
            let mut content = match self.content_of(&going, local.wakes) {
                Ok(content) => content,
                Err(error) => break Err(NotSent::Refused(error.to_string())),
            };
            content.splice(0..0, so_far.as_deref().map(note));
            let Some(session) = self.process.session() else {
                return;
            };
            match session.send(&handover, &content, &choice).await {
                Err(NotSent::Never(why)) if going.make_smaller(&why) => {
                    self.happened(Change {
                        items: going.back().into_iter().collect(),
                        ..Change::default()
                    });
                }
                sent => break sent,
            }
        };
        let Err(error) = sent else {
            let can = self.process.can();
            if !local.titled && !can.is_some_and(|can| can.names_threads) {
                let thread = self.thread;
                let _ = self.shared.updates.send(Update::NeedsTitle { thread });
            }
            return self.happened(Change {
                events: going.left_out,
                ..Change::default()
            });
        };
        tracing::warn!(
            "gen_ai.conversation.id" = %self.thread,
            "exception.message" = %error,
            "an agent didn't take a message"
        );
        if error == NotSent::Unsure {
            self.look_soon(false);
            return self.agent_was_cut_off(None);
        }
        if error == NotSent::NotSignedIn {
            let mut change = wasnt_taken(&handover);
            change.local = Some(before);
            self.happened(change);
            self.leave_agent(Change::default());
            if !self.has_a_newer_sign_in() {
                self.start_unheard();
            }
            return self.look_soon(false);
        }
        if error == NotSent::Stopped && fresh.is_none() {
            let mut change = wasnt_taken(&handover);
            change.local = Some(before);
            self.happened(change);
            self.look_soon(false);
            return self.leave_agent(Change::default());
        }
        if is_new {
            self.leave_the_new_one();
        }
        let mut change = Change {
            local: Some(before),
            ..Change::default()
        };
        let refused = going.said.first();
        let refused = refused.filter(|_| matches!(error, NotSent::Never(_)));
        if let Some(refused) = refused {
            change.events.extend(delivered(&going.said));
            change.items.push(ItemChange::Refuse(refused.id.clone()));
            self.look_soon(false);
        } else if let Some(local) = &mut change.local {
            local.hold.set(WaitsForYou::Failed);
        }
        change.and(wasnt_taken(&handover));
        let local = change.local.as_ref();
        let stuck = local.and_then(|local| self.fails_its_goal(local));
        change.events.extend(stuck);
        change.events.push(failed(&error.to_string()));
        self.happened(change);
    }

    fn hand_the_first(
        &mut self,
        local: &mut Local,
        going: &Going,
        has_a_past: bool,
        handover: &str,
    ) -> bool {
        let session = self.process.session_id();
        let mut change = Change::default();
        let mut ids = going.ids();
        if local.session.is_none() {
            (local.is_new_session, local.has_no_plans) = (true, true);
            change.items.push(ItemChange::WithdrawAll(PAST));
        }
        if let Some(id) = session.as_deref().filter(|_| has_a_past).map(past) {
            ids.insert(0, id.clone());
            let (id, starts) = (Id::Is(id), false);
            let upto = self.summary.seq;
            let body = Body::Past { upto };
            change.items.push(ItemChange::Put {
                item: NewItem { id, body, starts },
                shown_by: None,
            });
        }
        local.session = local.session.take().or(session);
        local.hold.next_turn_is_free = false;
        change.items.extend(self.drops_its_interrupt(local));
        local.began_with = Some(handover.to_owned());
        local.goal_turns.starts(going.is_for_the_goal());
        change.items.extend(going.puts_the_goal_in());
        local.withdraws = self.would_withdraw(going, handover);
        change.local = Some(local.clone());
        self.hand(change, ids, handover)
    }

    fn leave_the_new_one(&mut self) {
        self.process.leave();
    }

    fn start_agent(&mut self, going: &Going) {
        self.begin_trace(&self.content_of(going, 0).unwrap_or_default());
        let mut anew = self.next_local();
        anew.leave_session();
        anew.titled = true;
        let mut first = self.next_local();
        if first.is_new_session {
            first.leave_session();
        }
        let (first, anew) = (self.how_to_launch(&first), self.how_to_launch(&anew));
        let catalog = self.shared.catalog.clone();
        let runtime = self.shared.runtime.clone();
        let _in_its_turn = self.traced.span().entered();
        self.tried_sign_in = self.newest_sign_in();
        self.process.launch(catalog, runtime, first, anew);
    }

    pub(super) fn died_before_it_was_told(&mut self, error: Option<String>) {
        self.process.leave();
        if !self.would_rest() {
            let error = error.unwrap_or_else(|| NotSent::Stopped.to_string());
            self.couldnt_start(&error);
        }
    }

    pub(super) fn couldnt_start(&mut self, error: &str) {
        let mut local = self.next_local();
        local.hold.set(WaitsForYou::Failed);
        self.happened(Change {
            events: vec![failed(error)],
            local: Some(local),
            ..Change::default()
        });
    }

    fn content_of(&self, going: &Going, wakes: u32) -> Result<Vec<Block>> {
        let mut along = self.words_of(&going.along, going);
        if !going.are_messages {
            let along = joined(along).as_deref().map(note);
            let news = joined(self.words_of(&going.said, going)).unwrap_or_default();
            let news = match going.is_for_the_goal() {
                true => news,
                false => self.with_a_quiet_end(news, wakes),
            };
            let news = Block::text(news);
            return Ok(along.into_iter().chain([news]).collect());
        }
        let mut content = vec![];
        let store = &self.shared.store;
        for item in &going.said {
            if let Body::Message {
                message,
                content: said,
                ..
            } = &item.body
            {
                let mut said = said.clone();
                store.with(|store| store.whole(self.thread, &mut said))?;
                if let Some(files) = self.shared.files.get() {
                    let of = message.to_string();
                    files.save_what_no_agent_takes(self.thread, &of, &mut said)?;
                }
                goal::without_the_command(&mut said);
                content.extend(as_paths(said));
            }
        }
        if going.said.iter().any(|item| self.may_be_known(item, going)) {
            along.push(MESSAGE_MAY_BE_KNOWN.to_owned());
        }
        along.extend(self.says_its_a_goal(going));
        along.extend(self.says_whats_withdrawn(going));
        along.extend(self.shared.catalog.about_skills(self.thread, &content));
        content.extend(joined(along).as_deref().map(note));
        Ok(content)
    }

    fn may_be_known(&self, item: &Item, going: &Going) -> bool {
        let is_news = match item.body {
            Body::Over { .. } | Body::WaitOver { .. } => true,
            Body::WaitCancelled { .. }
            | Body::Goal { .. }
            | Body::Message { .. }
            | Body::Answer { .. }
            | Body::Secret { .. }
            | Body::PullRequest(_)
            | Body::GoOn { .. }
            | Body::Lost { .. }
            | Body::Setup { .. }
            | Body::Emptied
            | Body::App { .. }
            | Body::Note { .. }
            | Body::Past { .. } => false,
        };
        let says_nothing_else = !going.carries_on();
        item.is_doubtful && (is_news || says_nothing_else)
    }

    fn words_of(&self, items: &[Item], going: &Going) -> Vec<String> {
        let harness = self.shared.catalog.harness(self.summary.profile);
        let words = items.iter().map(|item| {
            let mut words = item.words(harness);
            if item.goes_on() {
                if going.items().any(|item| item.is_doubtful) {
                    words.push_str(" You may already have had what comes with this.");
                }
                let open = self.what_is_open(going);
                words.extend(open.map(|open| format!(" {open}")));
            }
            if self.may_be_known(item, going) {
                words.push_str(&format!("\n{MAY_BE_KNOWN}"));
            }
            words
        });
        words.collect()
    }

    fn with_a_quiet_end(&self, news: String, wakes: u32) -> String {
        if wakes == 0 || self.summary.parent.is_some() {
            return news;
        }
        format!("{news}\n\n{NOBODY_ASKED}")
    }

    pub(super) fn line_up(&mut self) {
        let slots = &self.shared.slots;
        self.slot = slots.take();
        if self.slot.is_some() {
            return self.look_soon(false);
        }
        let place = slots.line_up(self.thread);
        self.waiting = Some(Box::pin(place.comes()));
    }

    pub(super) fn begin_trace(&mut self, content: &[Block]) {
        let harness = self.shared.catalog.harness(self.summary.profile);
        let choice = &self.summary.choice;
        self.traced.begin(self.thread, harness, choice, content);
        self.shared.trace(self.thread, self.traced.here());
    }
}

fn joined(mut words: Vec<String>) -> Option<String> {
    let most = most_of_each(&words, MOST_NOTED);
    for words in &mut words {
        *words = cut(words, most);
    }
    (!words.is_empty()).then(|| words.join("\n\n"))
}

fn most_of_each(notes: &[String], mut room: usize) -> usize {
    let mut lengths: Vec<_> = notes.iter().map(|note| note.chars().count()).collect();
    lengths.sort_unstable();
    for (at, length) in lengths.iter().enumerate() {
        let share = room / (lengths.len() - at);
        if *length > share {
            return share;
        }
        room -= length;
    }
    MOST_NOTED
}

fn cut(text: &str, room: usize) -> String {
    match text.char_indices().nth(room) {
        Some((end, _)) => format!("{}… (The rest was too long.)", &text[..end]),
        None => text.to_owned(),
    }
}

fn take_longest(content: &mut Vec<Block>) -> Option<Block> {
    let length = |block: &Block| match block {
        Block::Text { text }
        | Block::Resource {
            data: Data::Text(text),
            ..
        } => text.len() as u64,
        Block::Resource {
            data: Data::Blob {
                bytes, text: true, ..
            },
            ..
        } => *bytes,
        _ => 0,
    };
    let said = content.iter().filter(|block| length(block) > 0).count();
    let longest = (0..content.len()).max_by_key(|at| length(&content[*at]))?;
    (said > 1).then(|| content.remove(longest))
}

fn name_of(block: &Block) -> String {
    let name = match block {
        Block::Text { text } => gist::line(text),
        Block::Resource { uri, .. } => Some(uri.clone()),
        _ => None,
    };
    name.unwrap_or_default()
}
