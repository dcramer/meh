use super::{
    Actor,
    inbox::{MOST_WAKES, now_waits_for_you, wrote},
    writing::{didnt_get, failed, stopped},
};
use crate::{
    adapter::{Capabilities, NotSent},
    notes::note,
    now_ms,
    store::{
        Change, StoreError,
        inbox::{Body, Item, ItemChange, MAY_BE_KNOWN},
    },
    worker::{Result, Update, WorkerError},
};
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    gist,
    id::MessageId,
    thread::WaitsForYou,
};
use tracing::Instrument;

pub(in crate::worker) const NOBODY_ASKED: &str = "The person didn't ask for this turn. If there's nothing in it for them, \
     end with only \"Nothing for you.\"";
pub(in crate::worker) const MOST_NOTED: usize = 200_000;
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

    fn delivered(&self) -> Option<EventKind> {
        let (mut messages, mut answers) = (vec![], vec![]);
        for item in self.items() {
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
                _ => {}
            }
        }
        let has_any = !messages.is_empty() || !answers.is_empty();
        has_any.then_some(EventKind::Delivered { messages, answers })
    }

    fn back(self) -> ItemChange {
        ItemChange::TheseComeBack {
            ids: self.back,
            is_doubtful: false,
        }
    }

    pub(super) fn carries_on(&self) -> bool {
        self.items().any(Item::goes_on)
    }
}

impl Actor {
    pub(super) fn is_put_off(&self) -> bool {
        self.summary.pause().is_some() || self.summary.sign_in.is_some()
    }

    pub(super) async fn hand_over(&mut self, between: bool) {
        let is_behind = self.unsaved.is_some() || self.out_of_room;
        if self.is_quitting || is_behind || self.is_put_off() {
            return;
        }
        let is_running = self.summary.as_stored().running;
        if self.agent_is_gone() {
            if is_running || self.agent_has_last_words() {
                return;
            }
            self.leave_agent(Change::default());
        }
        if self.agent.is_some() && self.has_yet_to_begin {
            return;
        }
        let can = self.agent.as_ref().map(|(agent, _)| agent.capabilities());
        let is_mid_turn = is_running && can.is_some();
        let may_steer = |can: Capabilities| {
            can.steer && (between || can.steers_at_once) && !self.local.is_stopping
        };
        if is_mid_turn && !can.is_some_and(may_steer) {
            return;
        }
        let mut items = self.waiting_items();
        items.retain(|item| item.is_shown() && !item.is_awaited(&self.summary));
        if self.local.waits_for_you.is_some() {
            let goes_on = items.iter().any(Item::goes_on) && self.local.next_turn_is_free;
            if is_mid_turn || !goes_on {
                return;
            }
            items.retain(|item| item.goes_on() || matches!(item.body, Body::Lost { .. }));
        }
        if !items.iter().any(|item| item.starts) {
            if is_running && !is_mid_turn && self.setup.is_none() {
                return self.record(stopped());
            }
            if !is_mid_turn || !items.iter().any(Item::is_news_of_a_subthread) {
                return;
            }
        }
        let is_asked = self.local.next_turn_is_free || items.iter().any(Item::is_from_a_person);
        if !is_asked && !is_running && self.local.wakes >= MOST_WAKES {
            return self.is_out_of_turns(&items);
        }
        if !is_running && !(self.account_is_ready() && self.has_slot()) {
            return;
        }
        let was_packed = self.local.removed;
        if let Err(error) = self.unpack().await {
            let mut local = self.next_local();
            local.hold(WaitsForYou::Failed);
            return self.happened(Change {
                events: vec![failed(&error.to_string())],
                local: Some(local),
                ..Change::default()
            });
        }
        if was_packed {
            return self.look_soon(between);
        }
        if self.unsaved.is_some() || self.begin_setup() {
            return;
        }
        if !is_running && self.agent_is_outdated() {
            self.close_agent().await;
            self.catch_up().await;
            if self.summary.as_stored().running || self.unsaved.is_some() {
                return;
            }
            self.leave_agent(Change::default());
        }
        let going = Going::new(items, is_mid_turn);
        if !self.hand(going.ids()) {
            return;
        }
        if is_mid_turn {
            return self.steer(going).await;
        }
        let is_first = self.local.session.is_none() && going.are_messages;
        self.start_turn(going, !is_asked && !is_first).await;
    }

    fn is_out_of_turns(&mut self, items: &[Item]) {
        let mut senders = vec![];
        for item in items {
            if let Body::Message {
                from: Some(from), ..
            } = &item.body
            {
                let sender = format!("\"{}\"", from.title);
                if !senders.contains(&sender) {
                    senders.push(sender);
                }
            }
        }
        let wrote = wrote(&senders);
        let news = items.iter().filter(|item| item.starts);
        let news = news.filter_map(Item::for_the_person);
        let news = news.chain([wrote.as_str()]).filter(|news| !news.is_empty());
        let news = news.collect::<Vec<_>>().join(" ");
        let mut local = self.next_local();
        local.hold(WaitsForYou::OutOfTurns);
        self.happened(Change {
            events: now_waits_for_you(WaitsForYou::OutOfTurns, &news).into(),
            local: Some(local),
            ..Change::default()
        });
    }

    fn hand(&mut self, ids: Vec<String>) -> bool {
        let handover = MessageId::made_at(now_ms()).to_string();
        let handed = self.commit(Change {
            items: vec![ItemChange::Hand { ids, handover }],
            ..Change::default()
        });
        let Err(error) = handed else {
            return true;
        };
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %self.thread, "couldn't note what an agent is told");
        self.out_of_room |= matches!(error, WorkerError::Store(StoreError::Full));
        self.has_missed_news = true;
        false
    }

    async fn steer(&mut self, going: Going) {
        let content = self.content_of(&going, 0);
        let Some((agent, _)) = &self.agent else {
            return;
        };
        let sent = match &content {
            Ok(content) => agent.steer(content).await,
            Err(error) => Err(NotSent::Refused(error.to_string())),
        };
        let mut change = Change::default();
        match sent {
            Ok(()) => {
                self.traced.told(&content.unwrap_or_default());
                let mut local = self.next_local();
                local.next_turn_is_free = false;
                change.local = Some(local);
                change.events.extend(going.delivered());
            }
            Err(error) => change.items.push(ItemChange::TheseComeBack {
                ids: going.ids(),
                is_doubtful: error == NotSent::Unsure,
            }),
        }
        self.happened(change);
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
        let mut local = self.next_local();
        let was_running = self.agent.is_some();
        let (mut is_new, mut so_far) = (false, None);
        if !was_running {
            match self.start_agent(&mut local, &going).await {
                Ok(((agent, _), _)) if !agent.is_signed_in() => return self.start_unheard(),
                Ok((running, before)) => {
                    (is_new, so_far) = (local.session.is_none(), before);
                    local.session = Some(running.0.session());
                    local.is_new_session |= is_new;
                    local.has_no_plans |= is_new;
                    self.counted_at_its_start = Some(local.counted.clone());
                    self.agent = Some(running);
                    self.has_new_tools = false;
                }
                Err(error) => {
                    meh_telemetry::report!(
                        error,
                        "gen_ai.conversation.id" = %self.thread,
                        "couldn't start an agent"
                    );
                    return self.couldnt_start(&error);
                }
            }
        }
        local.wakes += u32::from(is_counted);
        local.next_turn_is_free = false;
        let choice = self.summary.choice.clone();
        let sent = loop {
            let mut content = match self.content_of(&going, local.wakes) {
                Ok(content) => content,
                Err(error) => break Err(NotSent::Refused(error.to_string())),
            };
            content.splice(0..0, so_far.as_deref().map(note));
            let Some((agent, _)) = &mut self.agent else {
                return;
            };
            match agent.send(&content, &choice).await {
                Err(NotSent::Never(why)) if going.make_smaller(&why) => {}
                sent => break sent,
            }
        };
        if let Err(error) = &sent {
            tracing::warn!(
                "gen_ai.conversation.id" = %self.thread,
                "exception.message" = %error,
                "an agent didn't take a message"
            );
        }
        self.has_yet_to_begin = sent.is_ok();
        let error = match sent {
            Ok(()) => {
                let names = self.agent.as_ref().map(|(agent, _)| agent.capabilities());
                if !local.titled && !names.is_some_and(|can| can.names_threads) {
                    let thread = self.thread;
                    let _ = self.shared.updates.send(Update::NeedsTitle { thread });
                }
                let left_out = std::mem::take(&mut going.left_out);
                return self.happened(Change {
                    events: going.delivered().into_iter().chain(left_out).collect(),
                    items: vec![going.back()],
                    local: Some(local),
                });
            }
            Err(NotSent::Unsure) => {
                self.look_soon(false);
                return self.agent_was_cut_off(None);
            }
            Err(NotSent::Stopped) if was_running => {
                self.look_soon(false);
                return self.leave_agent(Change {
                    items: vec![ItemChange::ComeBack { is_doubtful: false }],
                    ..Change::default()
                });
            }
            Err(error) => error,
        };
        if is_new {
            self.agent = None;
            self.counted_at_its_start = None;
        }
        let (NotSent::Never(_), Some(refused)) = (&error, going.said.first()) else {
            return self.couldnt_start(&error.to_string());
        };
        let refused = ItemChange::Refuse(refused.id.clone());
        self.look_soon(false);
        self.happened(Change {
            events: going
                .delivered()
                .into_iter()
                .chain([failed(&error.to_string())])
                .collect(),
            items: vec![refused, ItemChange::ComeBack { is_doubtful: false }],
            ..Change::default()
        });
    }

    fn couldnt_start(&mut self, error: &str) {
        let mut local = self.next_local();
        local.hold(WaitsForYou::Failed);
        self.happened(Change {
            events: vec![failed(error)],
            items: vec![ItemChange::ComeBack { is_doubtful: false }],
            local: Some(local),
        });
    }

    fn start_unheard(&mut self) {
        self.tries_again = false;
        let signed_out = self.signed_out();
        self.happened(Change {
            events: vec![EventKind::TurnStarted, signed_out, stopped()],
            items: vec![ItemChange::ComeBack { is_doubtful: false }],
            ..Change::default()
        });
    }

    fn content_of(&self, going: &Going, wakes: u32) -> Result<Vec<Block>> {
        let mut along = self.words_of(&going.along, going);
        if !going.are_messages {
            let along = joined(along).as_deref().map(note);
            let news = joined(self.words_of(&going.said, going)).unwrap_or_default();
            let news = Block::text(self.with_a_quiet_end(news, wakes));
            return Ok(along.into_iter().chain([news]).collect());
        }
        let mut content = vec![];
        for item in &going.said {
            if let Body::Message { content: said, .. } = &item.body {
                content.extend(said.iter().cloned());
            }
        }
        let store = &self.shared.store;
        store.with(|store| store.whole(self.thread, &mut content))?;
        if going.said.iter().any(|item| self.may_be_known(item, going)) {
            along.push(MESSAGE_MAY_BE_KNOWN.to_owned());
        }
        content.extend(joined(along).as_deref().map(note));
        Ok(content)
    }

    fn may_be_known(&self, item: &Item, going: &Going) -> bool {
        let is_news = matches!(item.body, Body::Over { .. } | Body::WaitOver { .. });
        let says_nothing_else = self.local.session.is_some() && !going.carries_on();
        item.is_doubtful && (is_news || says_nothing_else)
    }

    fn words_of(&self, items: &[Item], going: &Going) -> Vec<String> {
        let words = items.iter().map(|item| {
            let mut words = item.words();
            if matches!(item.body, Body::GoOn { .. }) {
                if going.items().any(|item| item.is_doubtful) {
                    words.push_str(" You may already have had what comes with this.");
                }
                let open = self.what_is_open();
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

    fn has_slot(&mut self) -> bool {
        if self.slot.is_some() {
            return true;
        }
        if self.waiting.is_some() {
            return false;
        }
        let (slots, starts_anyway) = (&self.shared.slots, self.starts_anyway);
        self.slot = slots.take(starts_anyway);
        if self.slot.is_some() {
            self.starts_anyway = false;
            return true;
        }
        let place = slots.line_up(self.thread, starts_anyway);
        self.waiting = Some(Box::pin(place.comes()));
        false
    }

    pub(super) fn begin_trace(&mut self, content: &[Block]) {
        let harness = self.shared.launcher.harness(self.summary.profile);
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
