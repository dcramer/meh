use crate::phone::Ear;
use meh_client::{
    copies::{Copies, Copy},
    holds::Held,
    link::{Following, Link, Since},
    on_page::OnPage,
    outbox::Row,
};
use meh_link::api::{ThreadNews, TurnPage};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, Step},
    id::{DeviceId, MessageId, QuestionId, ThreadId},
    outline::Turn,
    thread::Summary,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn has_message(events: &[Event], message: MessageId) -> bool {
    events
        .iter()
        .rev()
        .any(|event| matches!(&event.kind, EventKind::UserMessage { id, .. } if *id == message))
}

const FRAMES: &str = "meh-app://frame/";

#[derive(serde::Serialize)]
struct Sending {
    #[serde(flatten)]
    row: Row,
    content: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    No,
    Loading,
    Offline,
    Gone,
}

impl Waiting {
    fn name(self) -> &'static str {
        match self {
            Self::No => "no",
            Self::Loading => "loading",
            Self::Offline => "offline",
            Self::Gone => "gone",
        }
    }
}

pub struct Page {
    ear: Ear,
    pub token: String,
    ready: bool,
    setup: Value,
    pub thread: Option<ThreadId>,
    copies: Copies,
    copy: Option<Copy>,
    asked_before: Option<u64>,
    shown: bool,
    held: Option<(ThreadId, Option<Held>)>,
    joined: bool,
    waiting: Waiting,
    sending: BTreeMap<ThreadId, Vec<Sending>>,
    sent: BTreeSet<MessageId>,
    pub following: Option<Following<ThreadNews>>,
}

pub enum Heard {
    Nothing,
    Ask(Value),
}

impl Page {
    pub fn new(ear: Ear, token: String, copies: Copies) -> Self {
        Self {
            ear,
            token,
            ready: false,
            setup: Value::Null,
            thread: None,
            copies,
            copy: None,
            asked_before: None,
            shown: false,
            held: None,
            joined: false,
            waiting: Waiting::No,
            sending: BTreeMap::new(),
            sent: BTreeSet::new(),
            following: None,
        }
    }

    fn call(&self, method: &str, arguments: &[String]) {
        if self.ready {
            let js = format!("meh.{method}({})", arguments.join(","));
            (self.ear)(json!({"heard": "page", "js": js}).to_string());
        }
    }

    fn json(value: &impl serde::Serialize) -> String {
        serde_json::to_string(value).unwrap_or_else(|_| "null".into())
    }

    pub fn set_up(&mut self, theme: &str, names: Value) {
        let setup = json!({
            "token": self.token,
            "theme": theme,
            "motion": "system",
            "pace": 1.0,
            "capabilities": {"device": "phone", "frames": FRAMES},
            "names": names,
        });
        if self.setup == setup {
            return;
        }
        let was = std::mem::replace(&mut self.setup, setup);
        if was.is_null() {
            return self.begin();
        }
        if was["theme"] != self.setup["theme"] {
            self.call("theme", &[Self::json(&self.setup["theme"])]);
        }
        if was["names"] != self.setup["names"] {
            self.call("names", &[Self::json(&self.setup["names"])]);
        }
    }

    pub fn set_held(&mut self, held: Option<(ThreadId, Option<Held>)>) {
        if self.held != held {
            self.held = held;
            self.tell_held();
        }
    }

    fn tell_held(&self) {
        if let Some((thread, held)) = &self.held {
            self.call("held", &[Self::json(thread), Self::json(held)]);
        }
    }

    fn begin(&self) {
        self.call("start", &[Self::json(&self.setup)]);
        self.tell_joined();
        self.call("round", &["false".into()]);
        self.call("place", &["null".into()]);
        self.tell_held();
    }

    pub fn set_joined(&mut self, joined: bool) {
        if self.joined != joined {
            self.joined = joined;
            self.tell_joined();
        }
    }

    fn tell_joined(&self) {
        let above = if self.joined { 0 } else { 8 };
        self.call("inset", &[above.to_string(), self.joined.to_string()]);
    }

    fn set_waiting(&mut self, waiting: Waiting) {
        self.waiting = waiting;
        let said = json!({"heard": "waiting", "thread": self.thread, "waiting": waiting.name()});
        (self.ear)(said.to_string());
    }

    pub fn open(&mut self, link: &Link, thread: ThreadId) {
        if self.thread == Some(thread) {
            return;
        }
        self.close();
        self.thread = Some(thread);
        self.copy = self.copies.open(thread);
        let after = self.copy.as_ref().map_or(0, Copy::seq);
        if after > 0 {
            self.set_waiting(Waiting::No);
            self.load();
        } else {
            self.set_waiting(Waiting::Loading);
        }
        self.following = Some(link.follow_thread(thread, Since::Newest(after)));
    }

    pub fn summary(&self) -> Option<&Summary> {
        self.copy.as_ref().map(|copy| &copy.summary)
    }

    fn on_page(&self) -> Option<OnPage> {
        self.summary().map(OnPage::from)
    }

    pub fn events(&self) -> &[Event] {
        self.copy.as_ref().map_or(&[], |copy| &copy.events)
    }

    pub fn close(&mut self) {
        self.following = None;
        let copy = self.copy.take();
        if let Some(thread) = self.thread.take() {
            self.copies.close(thread, copy);
        }
        self.asked_before = None;
        self.shown = false;
    }

    fn load(&mut self) {
        let (Some(thread), Some(summary)) = (self.thread, self.summary()) else {
            return;
        };
        self.call(
            "load",
            &[
                Self::json(&thread),
                Self::json(&OnPage::from(summary)),
                Self::json(&self.events()),
                "null".into(),
                self.sending_in(thread),
            ],
        );
        self.shown = self.ready;
    }

    fn sending_in(&self, thread: ThreadId) -> String {
        let its = self.sending.get(&thread);
        Self::json(&its.map_or(&[][..], Vec::as_slice))
    }

    fn landed(&mut self, thread: ThreadId, own: DeviceId, event: &Event) {
        if let EventKind::UserMessage { id, device, .. } = &event.kind
            && *device == Some(own)
            && let Some(its) = self.sending.get_mut(&thread)
        {
            its.retain(|message| message.row.id != *id);
        }
    }

    pub fn news(&mut self, news: ThreadNews, own: DeviceId) {
        match news {
            ThreadNews::Turns { page } => {
                let copy = Copy::from(*page);
                if let Some(thread) = self.thread {
                    for event in &copy.events {
                        self.landed(thread, own, event);
                    }
                }
                self.copy = Some(copy);
                if self.shown {
                    self.load();
                }
            }
            ThreadNews::Event { event } => self.event(event, own),
            ThreadNews::Live { live } => self.call("live", &[Self::json(&live)]),
            ThreadNews::CaughtUp => {
                self.asked_before = None;
                self.set_waiting(Waiting::No);
                if !self.shown {
                    self.load();
                }
            }
            ThreadNews::Offline => self.set_waiting(Waiting::Offline),
            ThreadNews::Gone => {
                self.set_waiting(Waiting::Gone);
                self.shown = false;
            }
        }
    }

    fn event(&mut self, event: Event, own: DeviceId) {
        let added = match &mut self.copy {
            Some(copy) => copy.add(event.clone()),
            None => Copy::start(event.clone()).map(|copy| self.copy = Some(copy)),
        };
        if added.is_err() {
            return;
        }
        if let Some(thread) = self.thread {
            self.landed(thread, own, &event);
        }
        if self.shown {
            self.call("append", &[Self::json(&event), Self::json(&self.on_page())]);
        }
    }

    pub fn wants_older(&mut self) -> Option<(ThreadId, u64)> {
        let before = self.copy.as_ref()?.before()?;
        if self.waiting != Waiting::No || self.asked_before == Some(before) {
            return None;
        }
        self.asked_before = Some(before);
        Some((self.thread?, before))
    }

    pub fn older(&mut self, thread: ThreadId, page: TurnPage) {
        let Some(copy) = self.copy.as_mut().filter(|_| self.thread == Some(thread)) else {
            return;
        };
        let older = copy.put_older(page);
        if self.shown && !older.is_empty() {
            self.call("older", &[Self::json(&older)]);
        }
    }

    pub fn turn(&mut self, thread: ThreadId, seq: u64, turn: Option<Turn>) {
        let Some(copy) = self.copy.as_mut().filter(|_| self.thread == Some(thread)) else {
            return;
        };
        let whole = turn.map(|turn| copy.put_turn(turn));
        self.call("turn", &[Self::json(&seq), Self::json(&whole)]);
    }

    pub fn sends(&mut self, thread: ThreadId, summary: &Summary, id: MessageId, text: String) {
        if !self.sent.insert(id) {
            return;
        }
        let content = vec![Block::Text { text }];
        let row = Row::on_its_way(id, summary, meh_client::now_ms());
        let its = self.sending.entry(thread).or_default();
        its.push(Sending { row, content });
        self.tell_sending(thread);
    }

    pub fn wasnt_sent(&mut self, message: MessageId) {
        self.sent.remove(&message);
        for its in self.sending.values_mut() {
            its.retain(|sending| sending.row.id != message);
        }
        if let Some(thread) = self.thread {
            self.tell_sending(thread);
        }
    }

    fn tell_sending(&self, thread: ThreadId) {
        if self.thread == Some(thread) {
            self.call("sending", &[self.sending_in(thread)]);
        }
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn has_message(&self, message: MessageId) -> bool {
        has_message(self.events(), message)
    }

    pub fn has_answer(&self, to: QuestionId) -> bool {
        self.events()
            .iter()
            .rev()
            .any(|event| matches!(&event.kind, EventKind::Answered { id, .. } if *id == to))
    }

    pub fn step(&self, thread: ThreadId, seq: u64, step: Option<&Step>) {
        if self.thread == Some(thread) {
            self.call("step", &[Self::json(&seq), Self::json(&step)]);
        }
    }

    pub fn app_reply(&self, thread: ThreadId, call: u64, reply: &Result<Value, String>) {
        if self.thread == Some(thread) {
            let reply = match reply {
                Ok(result) => json!({"result": result}),
                Err(error) => json!({"error": error}),
            };
            self.call("appReply", &[call.to_string(), Self::json(&reply)]);
        }
    }

    pub fn reply(&self, text: &str) {
        self.call("reply", &[Self::json(&text)]);
    }

    pub fn has_question(&self, thread: ThreadId) -> bool {
        self.thread == Some(thread)
            && self
                .summary()
                .is_some_and(|summary| summary.question.is_some())
    }

    pub fn heard(&mut self, said: Value) -> Heard {
        if said["call"] == "ready" && said.get("token").is_none() {
            self.ready = true;
            if !self.setup.is_null() {
                self.begin();
            }
            if self.waiting == Waiting::No || self.shown {
                self.load();
            }
            return Heard::Nothing;
        }
        if said["token"].as_str() != Some(self.token.as_str()) {
            return Heard::Nothing;
        }
        let from = said["thread"].as_str().and_then(|id| id.parse().ok());
        if from.is_some() && from != self.thread {
            return Heard::Nothing;
        }
        if said["call"] == "needEvents" {
            let after = said["after"].as_u64().unwrap_or_default();
            let missed: Vec<String> = self
                .events()
                .iter()
                .filter(|event| event.seq > after)
                .map(Self::json)
                .collect();
            for event in missed {
                self.call("append", &[event, Self::json(&self.on_page())]);
            }
            return Heard::Nothing;
        }
        Heard::Ask(said)
    }

    pub fn block_text(&self, seq: u64, index: usize) -> Option<String> {
        let event = self.events().iter().find(|event| event.seq == seq)?;
        let content = match &event.kind {
            EventKind::UserMessage { content, .. } | EventKind::AgentMessage { content, .. } => {
                content
            }
            _ => return None,
        };
        match content.get(index)? {
            Block::Text { text } => Some(text.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn the_page_hears_when_the_composer_joins_it_and_again_when_it_loads() {
        let heard = Arc::new(Mutex::new(vec![]));
        let ear: Ear = {
            let heard = heard.clone();
            Arc::new(move |said| heard.lock().expect("heard").push(said))
        };
        let mut page = Page::new(ear, "token".into(), Copies::default());
        page.set_up("dark", json!({}));
        let told = |inset: &str| {
            let said = std::mem::take(&mut *heard.lock().expect("heard"));
            let calls = said.iter().filter(|said| said.contains("meh.inset("));
            calls.filter(|said| said.contains(inset)).count()
        };
        page.heard(json!({"call": "ready"}));
        assert_eq!(told("meh.inset(8,false)"), 1);
        page.set_joined(true);
        page.set_joined(true);
        assert_eq!(told("meh.inset(0,true)"), 1);
        page.heard(json!({"call": "ready"}));
        assert_eq!(told("meh.inset(0,true)"), 1);
    }

    #[test]
    fn the_page_shows_what_is_being_sent_until_it_arrived_or_failed() {
        let heard = Arc::new(Mutex::new(vec![]));
        let ear: Ear = {
            let heard = heard.clone();
            Arc::new(move |said| heard.lock().expect("heard").push(said))
        };
        let mut page = Page::new(ear, "token".into(), Copies::default());
        page.heard(json!({"call": "ready"}));
        let (thread, own) = (ThreadId::made_at(1), DeviceId::made_at(2));
        page.thread = Some(thread);
        let said = |seq, id, device| Event {
            seq,
            at_ms: 1,
            kind: EventKind::UserMessage {
                id,
                content: vec![Block::text("Go on")],
                device: Some(device),
                queued: false,
                from: None,
            },
        };
        let created = EventKind::Created {
            title: "Fix the race".into(),
            profile: meh_proto::id::ProfileId::made_at(1),
            choice: meh_proto::event::ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
        };
        let created = Event {
            seq: 1,
            at_ms: 1,
            kind: created,
        };
        let summary = Summary::start(&created).expect("a thread");
        page.event(created, own);
        let [first, second] = [1, 2].map(MessageId::made_at);
        let sends = |page: &mut Page, id| page.sends(thread, &summary, id, "Go on".into());
        let shows = |page: &Page| page.sending_in(thread).matches("\"busy\":true").count();
        let calls = || {
            let said = std::mem::take(&mut *heard.lock().expect("heard"));
            said.iter()
                .filter(|said| said.contains("meh.sending("))
                .count()
        };
        for id in [first, first, second] {
            sends(&mut page, id);
        }
        assert_eq!((shows(&page), calls()), (2, 2), "each once");

        page.event(said(2, first, DeviceId::made_at(9)), own);
        assert_eq!(shows(&page), 2, "another device's isn't ours");
        page.event(said(3, first, own), own);
        assert_eq!(shows(&page), 1);
        sends(&mut page, first);
        assert_eq!(shows(&page), 1, "it's in the thread now");

        page.wasnt_sent(second);
        assert_eq!((shows(&page), calls()), (0, 1));
        sends(&mut page, second);
        assert_eq!((shows(&page), calls()), (1, 1), "you sent it again");
    }

    #[test]
    fn a_call_is_answered_only_in_the_thread_it_came_from() {
        let heard = Arc::new(Mutex::new(vec![]));
        let ear: Ear = {
            let heard = heard.clone();
            Arc::new(move |said| heard.lock().expect("heard").push(said))
        };
        let mut page = Page::new(ear, "token".into(), Copies::default());
        page.heard(json!({"call": "ready"}));
        let (here, elsewhere) = (ThreadId::made_at(1), ThreadId::made_at(2));
        page.thread = Some(here);
        page.app_reply(elsewhere, 7, &Ok(json!({"a": 1})));
        page.app_reply(here, 8, &Ok(json!({"a": 1})));
        page.app_reply(here, 9, &Err("No".into()));
        let said = heard.lock().expect("heard").join("\n");
        assert!(!said.contains("appReply(7"), "{said}");
        assert!(
            said.contains(r#"appReply(8,{\"result\":{\"a\":1}})"#),
            "{said}"
        );
        assert!(said.contains(r#"appReply(9,{\"error\":\"No\"})"#), "{said}");
    }

    #[test]
    fn a_frame_without_the_token_cant_speak_for_the_page() {
        let mut page = Page::new(Arc::new(|_| {}), "token".into(), Copies::default());
        let answer = json!({"call": "answer", "question": "q", "text": "forged"});
        assert!(matches!(page.heard(answer.clone()), Heard::Nothing));
        let mut guessed = answer.clone();
        guessed["token"] = json!("guess");
        assert!(matches!(page.heard(guessed), Heard::Nothing));
        let mut own = answer;
        own["token"] = json!("token");
        assert!(matches!(page.heard(own), Heard::Ask(_)));
    }

    fn shows_a_page(seq: u64) -> Event {
        let kind = json!({"kind": "shown", "by": "show", "content": [
            {"type": "resource", "uri": "meh://shown/a", "mime": "text/html", "data": {"text": "<p>hi"}},
        ]});
        let mut event = kind;
        event["seq"] = seq.into();
        event["at_ms"] = 0.into();
        serde_json::from_value(event).expect("an event")
    }

    fn skips(seq: u64, last: u64) -> Event {
        let event = json!({"kind": "skipped", "seq": seq, "at_ms": 0, "last": last});
        serde_json::from_value(event).expect("an event")
    }

    fn turn_of(events: Vec<Event>) -> Turn {
        Turn {
            first: events.first().map_or(0, |event| event.seq),
            last: events.last().map_or(0, Event::last_seq),
            events,
        }
    }

    #[test]
    fn a_page_is_served_once_its_turn_is_loaded_or_unfolded() {
        let mut page = Page::new(Arc::new(|_| {}), "token".into(), Copies::default());
        let thread = ThreadId::made_at(1);
        let has = |page: &Page, seq: u64| {
            let path = format!("/{thread}/{seq}/0");
            meh_client::frames::at(&path, thread, page.events()).is_some()
        };
        let created: Event = serde_json::from_value(json!({
            "kind": "created", "seq": 1, "at_ms": 0, "title": "Pages",
            "profile": meh_proto::id::ProfileId::made_at(1), "choice": {"model": "opus", "effort": "high"},
        }))
        .expect("an event");
        let summary = Summary::start(&created).expect("a summary");
        let loaded = |turn: Turn, before: Option<u64>| TurnPage {
            summary: summary.clone(),
            turns: vec![turn],
            before,
        };
        page.thread = Some(thread);
        let newest = turn_of(vec![skips(5, 7), shows_a_page(8)]);
        page.copy = Some(Copy::from(loaded(newest, Some(5))));
        assert!(has(&page, 8) && !has(&page, 6) && !has(&page, 4));

        page.older(
            thread,
            loaded(turn_of(vec![skips(1, 3), shows_a_page(4)]), None),
        );
        assert!(has(&page, 4) && !has(&page, 6));

        let whole = vec![skips(5, 5), shows_a_page(6), skips(7, 7), shows_a_page(8)];
        page.turn(thread, 5, Some(turn_of(whole)));
        assert!(has(&page, 4) && has(&page, 6) && has(&page, 8));
    }
}
