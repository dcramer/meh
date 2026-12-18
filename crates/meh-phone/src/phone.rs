use crate::{
    drafts::{self, Drafts, GIVE_UP_MINUTES, Outgoing},
    page::{Page, has_message},
    view,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    blocks,
    board::{Board, Happened, Notice, Problem},
    changes::Shown,
    compose,
    copies::{Copies, Copy, Limits, OLDER_TURNS},
    fence::Fence,
    frames, holds,
    link::{Following, Link, Network, Told, forget_this_app},
    now_ms, read_link,
    said::{self, BlockRef, Opens, Said},
    sidebar,
};
use meh_link::{
    api::{News, StartThread, ThreadCommand, TurnPage, Why, for_thread},
    client::{self, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    reporting,
    shared::{Op, Where},
};
use meh_proto::{
    content::{Block, Data},
    event::Step,
    extension::Notes,
    id::{BlobId, DeviceId, MessageId, ProjectId, QuestionId, ThreadId},
    outline::Turn,
    thread::Summary,
};
use rand::RngExt as _;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::MissedTickBehavior,
};

const COPIES: Limits = Limits {
    early: 50,
    bytes: 8 << 20,
    pictures: 0,
};

const TRY_AGAIN: Duration = Duration::from_secs(5);
const SAY_ITS_USED: Duration = Duration::from_secs(60);

pub type Ear = Arc<dyn Fn(String) + Send + Sync>;

pub struct Phone {
    asks: UnboundedSender<Asked>,
    ear: Ear,
    fence: Arc<Mutex<Fence>>,
    _network: Network,
}

#[derive(Debug, Deserialize)]
struct Asked {
    #[serde(default)]
    id: Option<u64>,
    #[serde(flatten)]
    ask: Ask,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
enum Ask {
    Pair {
        link: String,
        #[serde(default)]
        code: String,
        name: String,
    },
    Forget,
    InFront,
    InBack,
    Covered {
        on: bool,
    },
    Leaving,
    Theme {
        theme: String,
    },
    Open {
        thread: ThreadId,
    },
    Close,
    Join {
        on: bool,
    },
    PageSaid {
        said: Value,
    },
    Say {
        thread: ThreadId,
        text: String,
    },
    Start {
        project: ProjectId,
        text: String,
    },
    Answer {
        thread: ThreadId,
        text: String,
    },
    Blob {
        thread: ThreadId,
        blob: BlobId,
    },
    Frame {
        path: String,
    },
    Jump {
        typed: String,
    },
    Draft {
        key: String,
        text: String,
    },
    NewCode,
    RemoveDevice {
        device: DeviceId,
    },
}

enum Done {
    Paired(Result<Box<(Paired, DeviceKey)>, String>, Option<u64>),
    Sent(ThreadId, MessageId, Result<(), ClientError>),
    Looked(ThreadId, Option<Box<Copy>>),
    Started(Option<u64>, ThreadId, Result<(), ClientError>),
    Answered(Answer, Result<(), ClientError>),
    Forgot(Option<u64>),
    Step(ThreadId, u64, Option<Step>),
    Turn(ThreadId, u64, Option<Turn>),
    Older(ThreadId, Box<TurnPage>),
    AppCalled(ThreadId, u64, Result<Value, String>),
}

#[derive(Clone, PartialEq)]
enum Standing {
    Unpaired,
    Connecting,
    Online,
    Offline(String),
    Removed(String),
    TooOld,
}

impl Phone {
    pub fn start(home: PathBuf, ear: Ear) -> io::Result<Self> {
        std::fs::create_dir_all(&home)?;
        reporting::resume(&home);
        let network = Network::start()?;
        let (asks, heard) = unbounded_channel();
        let (done, finished) = unbounded_channel();
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let drafts = Drafts::load(&drafts::file(&home));
        let copies = Copies::new(COPIES);
        let fence = Arc::new(Mutex::new(Fence::raise()));
        let (board, happened) = Board::new();
        let actor = Actor {
            drafts,
            fence: fence.clone(),
            home,
            ear: ear.clone(),
            runtime: network.handle(),
            board,
            standing: Standing::Unpaired,
            news: None,
            page: Page::new(ear.clone(), token, copies.clone()),
            copies,
            done,
            going: BTreeMap::new(),
            answering: BTreeMap::new(),
            dirty: false,
            in_front: false,
            covered: false,
            theme: "dark".into(),
        };
        network.handle().spawn(actor.run(heard, finished, happened));
        Ok(Self {
            asks,
            ear,
            fence,
            _network: network,
        })
    }

    pub fn raise_fence(&self) -> u16 {
        let mut fence = self.fence.lock().unwrap_or_else(PoisonError::into_inner);
        fence.raise_again();
        fence.port()
    }

    pub fn ask(&self, asked: &str) {
        match serde_json::from_str::<Asked>(asked) {
            Ok(asked) => drop(self.asks.send(asked)),
            Err(error) => {
                let id = serde_json::from_str::<Value>(asked)
                    .ok()
                    .and_then(|it| it["id"].as_u64());
                let said = json!({"heard": "reply", "id": id, "error": format!("the app asked something odd: {error}")});
                (self.ear)(said.to_string());
            }
        }
    }
}

struct Actor {
    drafts: Drafts,
    fence: Arc<Mutex<Fence>>,
    home: PathBuf,
    ear: Ear,
    runtime: Handle,
    board: Board,
    standing: Standing,
    news: Option<Following<Told>>,
    page: Page,
    copies: Copies,
    done: UnboundedSender<Done>,
    going: BTreeMap<ThreadId, MessageId>,
    answering: BTreeMap<ThreadId, Answering>,
    dirty: bool,
    in_front: bool,
    covered: bool,
    theme: String,
}

struct Answer {
    asked: Option<u64>,
    thread: ThreadId,
    text: String,
    from_outside: bool,
}

struct Answering {
    typed: String,
    question: Option<QuestionId>,
    on_its_way: bool,
}

fn is_certain(error: &ClientError) -> bool {
    matches!(error, ClientError::Refused { code, .. } if code.is_certain())
}

async fn next<T>(following: Option<&mut Following<T>>) -> Option<T> {
    match following {
        Some(following) => following.news.recv().await,
        None => std::future::pending().await,
    }
}

fn paired_file(home: &Path) -> PathBuf {
    home.join("paired.json")
}

fn key_file(home: &Path) -> PathBuf {
    home.join("key")
}

fn words(error: &ClientError) -> String {
    match error {
        ClientError::Unreachable { address } => {
            format!(
                "Nothing answered at {address}. Is this phone on the same network, or on Tailscale?"
            )
        }
        other => {
            let said = other.to_string();
            let mut letters = said.chars();
            letters.next().map_or(said.clone(), |first| {
                first.to_uppercase().chain(letters).collect()
            })
        }
    }
}

fn copied(block: &Block, bytes: Vec<u8>) -> Value {
    match block {
        Block::Image { mime, .. } => {
            json!({"heard": "copy", "mime": mime, "bytes": STANDARD.encode(bytes)})
        }
        _ => json!({"heard": "copy", "text": String::from_utf8_lossy(&bytes)}),
    }
}

fn saved(block: &Block, bytes: Vec<u8>) -> Value {
    json!({"heard": "save", "name": frames::file_name(block), "bytes": STANDARD.encode(bytes)})
}

impl Actor {
    fn tell(&self, said: Value) {
        (self.ear)(said.to_string());
    }

    fn reply(&self, id: Option<u64>, answer: Result<Value, String>) {
        let Some(id) = id else {
            if let Err(error) = answer {
                self.tell(json!({"heard": "trouble", "text": error}));
            }
            return;
        };
        match answer {
            Ok(value) => self.tell(json!({"heard": "reply", "id": id, "ok": value})),
            Err(error) => self.tell(json!({"heard": "reply", "id": id, "error": error})),
        }
    }

    fn own(&self) -> Option<DeviceId> {
        self.board.link.as_ref().map(|link| link.paired().device)
    }

    fn tell_standing(&self) {
        let (standing, why) = match &self.standing {
            Standing::Unpaired => ("unpaired", None),
            Standing::Connecting => ("connecting", None),
            Standing::Online => ("online", None),
            Standing::Offline(why) => ("offline", Some(why.clone())),
            Standing::Removed(why) => ("removed", Some(why.clone())),
            Standing::TooOld => (
                "too_old",
                Some("This app is too old for your gateway. Update it".to_owned()),
            ),
        };
        let gateway = self
            .board
            .link
            .as_ref()
            .map(|link| link.paired().gateway_name.clone());
        self.tell(json!({
            "heard": "standing",
            "standing": standing,
            "why": why,
            "gateway": gateway,
            "you": self.own(),
        }));
    }

    fn set_standing(&mut self, standing: Standing) {
        if self.standing != standing {
            let online = standing == Standing::Online;
            if online {
                meh_telemetry::happened("reach the gateway").tell();
            } else if self.standing == Standing::Online && matches!(standing, Standing::Offline(_))
            {
                meh_telemetry::happened("lose the gateway").tell();
            }
            self.standing = standing;
            self.tell_standing();
            if online {
                self.send_next();
            }
        }
    }

    fn keep_drafts(&self) {
        if let Err(error) = self.drafts.save(&drafts::file(&self.home)) {
            meh_telemetry::report!(error, "couldn't keep what was typed");
            let text = format!("Couldn't keep what you typed: {error}");
            self.tell(json!({"heard": "trouble", "text": text}));
        }
    }

    fn tell_drafts(&self) {
        self.tell(json!({"heard": "drafts", "drafts": self.drafts.typed}));
    }

    fn tell_draft(&self, key: &str, text: &str) {
        self.tell(json!({"heard": "draft", "key": key, "text": text}));
    }

    fn put_back(&mut self, thread: ThreadId, why: &str) {
        let Some(back) = self.drafts.put_back(thread) else {
            return;
        };
        self.keep_drafts();
        for message in back.messages {
            self.page.wasnt_sent(message);
        }
        self.tell_draft(&back.key, &back.text);
        self.tell(json!({"heard": "trouble", "text": why}));
    }

    fn gave_up(&self, thread: ThreadId, may_have_arrived: bool) -> String {
        let title = self.summary_of(thread).map(|summary| summary.title);
        let place = title.map_or_else(
            || "Your message".into(),
            |it| format!("Your message in “{it}”"),
        );
        match may_have_arrived {
            true => format!(
                "{place} got no answer for {GIVE_UP_MINUTES} minutes, so it's back in the composer. It may have arrived, so look before you change it and send it again"
            ),
            false => format!(
                "{place} didn't get through for {GIVE_UP_MINUTES} minutes, so it's back in the composer"
            ),
        }
    }

    fn give_up_late(&mut self) {
        for outgoing in self.drafts.first_of_each() {
            let thread = outgoing.thread;
            if !outgoing.is_late(now_ms()) || self.going.contains_key(&thread) {
                continue;
            }
            match (&self.standing, &self.board.link) {
                (Standing::Connecting, _) => {}
                (Standing::Online, Some(link)) => {
                    self.going.insert(thread, outgoing.message);
                    let (asked, done) = (link.turns(thread, None, OLDER_TURNS), self.done.clone());
                    self.runtime.spawn(async move {
                        let _ = done.send(Done::Looked(
                            thread,
                            asked.await.ok().map(|page| Box::new(page.into())),
                        ));
                    });
                }
                _ => self.put_back(thread, &self.gave_up(thread, true)),
            }
        }
    }

    fn looked(&mut self, thread: ThreadId, log: Option<Box<Copy>>) {
        self.going.remove(&thread);
        if let Some(log) = &log {
            let left = self
                .drafts
                .landed(thread, |id| has_message(&log.events, id));
            self.keep_drafts();
            if let Some(left) = left {
                self.tell_draft(&thread.to_string(), &left);
            }
        }
        let first = self.drafts.first_of_each();
        let first = first.into_iter().find(|it| it.thread == thread);
        if let Some(first) = first.filter(|it| it.is_late(now_ms())) {
            let reaches = |log: &Copy| {
                log.events
                    .first()
                    .is_some_and(|it| it.seq <= first.after + 1)
            };
            let saw_it_all = log.is_some_and(|log| log.before().is_none() || reaches(&log));
            self.put_back(thread, &self.gave_up(thread, !saw_it_all));
        }
        self.send_next();
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the page shows the message while it's sent"
    )]
    fn send_next(&mut self) {
        self.give_up_late();
        let Some(link) = self.board.link.clone() else {
            return;
        };
        for outgoing in self.drafts.first_of_each() {
            let Outgoing {
                thread,
                message,
                text,
                ..
            } = outgoing.clone();
            if outgoing.is_late(now_ms()) || self.going.contains_key(&thread) {
                continue;
            }
            self.going.insert(thread, message);
            let asked = link.tell_thread(
                thread,
                ThreadCommand::Send {
                    id: Some(message),
                    content: vec![Block::Text { text }],
                    from: None,
                },
            );
            let done = self.done.clone();
            self.runtime.spawn(async move {
                let _ = done.send(Done::Sent(thread, message, asked.await.map(drop)));
            });
        }
    }

    fn sent(&mut self, thread: ThreadId, message: MessageId, answer: Result<(), ClientError>) {
        if self.going.get(&thread) != Some(&message) {
            return;
        }
        self.going.remove(&thread);
        match answer {
            Ok(()) => {
                self.drafts.sent(message);
                self.keep_drafts();
                self.send_next();
            }
            Err(error @ ClientError::Refused { .. }) => self.put_back(thread, &words(&error)),
            Err(_) => {}
        }
    }

    fn started(&mut self) {
        let threads = &self.board.index.threads;
        if self.drafts.started(|thread| threads.contains_key(&thread)) {
            self.keep_drafts();
            self.tell_draft(drafts::NEW, "");
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the message box keeps the answer until the gateway has it"
    )]
    fn answer(&mut self, link: &Link, question: QuestionId, answer: Answer) {
        let thread = answer.thread;
        if !answer.from_outside
            && let Some(answering) = self.answering.get_mut(&thread)
        {
            answering.question = Some(question);
            answering.on_its_way = true;
        }
        let command = ThreadCommand::Answer {
            question,
            answer: answer.text.clone(),
        };
        let (asked, done) = (link.tell_thread(thread, command), self.done.clone());
        self.runtime.spawn(async move {
            let taken = asked.await.map(drop);
            let _ = done.send(Done::Answered(answer, taken));
        });
    }

    fn keep_words(&mut self, thread: ThreadId, words: String) {
        let (key, text) = self.drafts.above(thread, words);
        self.keep_drafts();
        self.tell_draft(&key, &text);
    }

    fn answer_taken(&mut self, thread: ThreadId, answer: Option<&str>) {
        let Some(Answering { typed, .. }) = self.answering.remove(&thread) else {
            return;
        };
        let is_a_number = typed.len() == 1 && typed.parse::<u8>().is_ok_and(|it| it > 0);
        if answer.is_some_and(|answer| answer.trim() != typed) && !is_a_number {
            return;
        }
        let key = thread.to_string();
        if self.drafts.clear(&key, &typed) {
            self.keep_drafts();
            self.tell_draft(&key, "");
        }
    }

    fn answered(&mut self, answer: Answer, taken: Result<(), ClientError>) {
        let Answer {
            asked: id,
            thread,
            text: answer,
            from_outside,
        } = answer;
        let Err(error) = taken else {
            self.answer_taken(thread, Some(&answer));
            self.tell(json!({"heard": "answered", "thread": thread}));
            return self.reply(id, Ok(Value::Null));
        };
        let mut why = words(&error);
        if from_outside {
            self.keep_words(thread, answer);
        }
        if is_certain(&error) {
            self.answering.remove(&thread);
        } else {
            if let Some(answering) = self.answering.get_mut(&thread) {
                answering.on_its_way = false;
            }
            why = format!(
                "{why} Your answer may have arrived. You can send it again: an agent takes only one"
            );
        }
        self.reply(id, Err(why));
    }

    fn show(&mut self, change: impl FnOnce(&mut Board)) {
        change(&mut self.board);
        self.dirty = true;
    }

    fn happened(&mut self, happened: Happened) {
        for notice in self.board.happened(happened) {
            match notice {
                Notice::Problem(Problem { what, why, .. }) => {
                    self.tell(json!({"heard": "trouble", "text": format!("{what}: {why}")}));
                }
                Notice::SettingsAreBack => {}
            }
        }
        self.dirty = true;
    }

    fn page_changed(&mut self) {
        let Some(thread) = self.page.thread else {
            return;
        };
        let answered = self.answering.get(&thread).and_then(|it| it.question);
        if answered.is_some_and(|question| self.page.has_answer(question)) {
            self.answer_taken(thread, None);
        }
        if !self.drafts.waits_for(thread) {
            return;
        }
        let was = self.drafts.clone();
        if let Some(left) = self.drafts.landed(thread, |id| self.page.has_message(id)) {
            self.tell_draft(&thread.to_string(), &left);
        }
        if was != self.drafts {
            self.keep_drafts();
        }
        if self.page.is_shown()
            && let Some(summary) = self.page.summary().cloned()
        {
            for outgoing in &self.drafts.outbox {
                if outgoing.thread == thread {
                    let (message, text) = (outgoing.message, outgoing.text.clone());
                    self.page.sends(thread, &summary, message, text);
                }
            }
        }
    }

    async fn run(
        mut self,
        mut asks: UnboundedReceiver<Asked>,
        mut done: UnboundedReceiver<Done>,
        mut happened: UnboundedReceiver<Happened>,
    ) {
        self.tell_drafts();
        self.resume();
        self.tell_standing();
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        let mut again = tokio::time::interval(TRY_AGAIN);
        again.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut used = tokio::time::interval(SAY_ITS_USED);
        used.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                asked = asks.recv() => match asked {
                    Some(asked) => self.ask(asked),
                    None => return,
                },
                Some(finished) = done.recv() => self.finished(finished),
                Some(it) = happened.recv() => self.happened(it),
                Some(told) = next(self.news.as_mut()) => self.told(told),
                Some(news) = next(self.page.following.as_mut()) => {
                    if let Some(own) = self.own() {
                        self.page.news(news, own);
                        self.page_changed();
                        self.bring_older();
                    }
                }
                _ = again.tick(), if !self.drafts.outbox.is_empty() => {
                    self.give_up_late();
                    if self.standing == Standing::Online {
                        self.send_next();
                    }
                }
                _ = tick.tick(), if self.dirty => self.flush(),
                _ = used.tick(), if self.in_front => self.say_its_used(),
            }
        }
    }

    fn bring_older(&mut self) {
        let Some(link) = self.board.link.clone() else {
            return;
        };
        let Some((thread, before)) = self.page.wants_older() else {
            return;
        };
        let (asked, done) = (
            link.turns(thread, Some(before), OLDER_TURNS),
            self.done.clone(),
        );
        self.runtime.spawn(async move {
            if let Ok(page) = asked.await {
                let _ = done.send(Done::Older(thread, Box::new(page)));
            }
        });
    }

    fn flush(&mut self) {
        self.dirty = false;
        let Some(own) = self.own() else { return };
        self.read_open();
        self.tell(view::build(&self.board.index, own, self.page.thread));
        self.page
            .set_up(&self.theme, view::names(&self.board.index, own));
        let thread = self.page.thread;
        let held = |thread| (thread, holds::of(&self.board.index, thread, now_ms()));
        self.page.set_held(thread.map(held));
    }

    fn read_open(&mut self) {
        let is_seen = self.in_front && !self.covered && self.standing == Standing::Online;
        let Some(thread) = self.page.thread.filter(|_| is_seen) else {
            return;
        };
        self.board.read(thread);
    }

    fn say_its_used(&self) {
        if let Some(link) = &self.board.link {
            link.say_its_used();
        }
    }

    fn resume(&mut self) {
        let paired = std::fs::read(paired_file(&self.home))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Paired>(&bytes).ok());
        if let Some(paired) = paired.filter(|_| key_file(&self.home).exists()) {
            self.connect(paired);
        }
    }

    fn save(&self, paired: &Paired) {
        if let Ok(text) = serde_json::to_vec_pretty(paired) {
            let _ = std::fs::write(paired_file(&self.home), text);
        }
    }

    fn follow_diagnostics(&self) {
        let state = &self.board.index.state;
        state.apply_to_reports();
        if let Err(error) = reporting::save(&self.home, state) {
            meh_telemetry::report!(error, "couldn't save the diagnostics setting");
        }
    }

    fn connect(&mut self, paired: Paired) {
        self.news = None;
        self.page.close();
        let key = match DeviceKey::load_or_create(&key_file(&self.home)) {
            Ok(key) => key,
            Err(error) => return self.set_standing(Standing::Offline(error.to_string())),
        };
        match Link::new(paired, key, self.runtime.clone()) {
            Ok(link) => {
                self.news = Some(link.follow());
                self.board.link = Some(link);
                self.set_standing(Standing::Connecting);
            }
            Err(error) => self.set_standing(Standing::Offline(words(&error))),
        }
    }

    fn told(&mut self, told: Told) {
        match told {
            Told::News(news) => {
                match &news {
                    News::All { .. } if self.standing == Standing::Online => self.send_next(),
                    News::All { .. } => self.set_standing(Standing::Online),
                    News::Alert {
                        thread, why, text, ..
                    } => {
                        let why = match why {
                            Why::NeedsYou => "needs_you",
                            Why::Failed => "failed",
                            Why::Finished => "finished",
                        };
                        let title = self
                            .board
                            .index
                            .threads
                            .get(thread)
                            .map(|it| it.summary.title.clone());
                        let mut said = json!({"heard": "alert", "thread": thread, "why": why, "text": text, "title": title, "choices": []});
                        let asked = self
                            .board
                            .link
                            .as_ref()
                            .map(|link| link.turns(*thread, None, 2));
                        let ear = self.ear.clone();
                        self.runtime.spawn(async move {
                            if let Some(asked) = asked
                                && let Ok(page) = asked.await
                            {
                                let events = Copy::from(page).events;
                                let choices =
                                    events.iter().rev().find_map(|event| match &event.kind {
                                        meh_proto::event::EventKind::Asked { choices, .. } => {
                                            Some(choices.clone())
                                        }
                                        _ => None,
                                    });
                                said["choices"] = json!(choices.unwrap_or_default());
                            }
                            ear(said.to_string());
                        });
                    }
                    _ => {}
                }
                let learns = matches!(news, News::All { .. } | News::State { .. });
                let is_back = matches!(news, News::All { .. });
                self.board.index.beneath(|index| index.apply(news));
                if learns {
                    self.follow_diagnostics();
                }
                self.started();
                if is_back {
                    self.board.is_back();
                    self.copies.is_back(&self.board.index);
                }
                if let Some(link) = &self.board.link {
                    self.copies.keep_up(link, &self.board.index);
                }
                if learns
                    && let Some(link) = &self.board.link
                    && let Some(addresses) = link.learn(&self.board.index.state)
                {
                    let mut paired = link.paired().clone();
                    paired.addresses = addresses;
                    self.save(&paired);
                }
                self.dirty = true;
            }
            Told::Offline(why) => self.set_standing(Standing::Offline(why)),
            Told::Refused(why) => self.set_standing(Standing::Removed(why)),
            Told::Suspended(why) => self.set_standing(Standing::Offline(why)),
            Told::TooOld => self.set_standing(Standing::TooOld),
            Told::Moved(paired) => {
                self.save(&paired);
                self.connect(*paired);
            }
        }
    }

    fn finished(&mut self, done: Done) {
        match done {
            Done::Paired(Ok(paired), id) => {
                let (paired, key) = *paired;
                if let Err(error) = key.replace(&key_file(&self.home)) {
                    return self.reply(id, Err(format!("Couldn't keep this phone's key: {error}")));
                }
                self.save(&paired);
                self.board.index = Shown::default();
                self.copies.forget();
                self.connect(paired.clone());
                self.reply(id, Ok(json!({"gateway": paired.gateway_name})));
            }
            Done::Paired(Err(error), id) => self.reply(id, Err(error)),
            Done::Sent(thread, message, answer) => self.sent(thread, message, answer),
            Done::Looked(thread, log) => self.looked(thread, log),
            Done::Started(id, thread, answer) => {
                let is_there = self.board.index.threads.contains_key(&thread);
                let answer = match answer {
                    Err(error) if !is_there => {
                        let why = words(&error);
                        if is_certain(&error) {
                            self.drafts.didnt_start(thread);
                            self.keep_drafts();
                            Err(why)
                        } else {
                            Err(format!(
                                "{why} It may have started. Sending the same words again won't start another"
                            ))
                        }
                    }
                    _ => {
                        self.drafts.started(|started| started == thread);
                        self.keep_drafts();
                        Ok(json!(thread))
                    }
                };
                self.reply(id, answer);
            }
            Done::Answered(answer, taken) => self.answered(answer, taken),
            Done::Step(thread, seq, step) => self.page.step(thread, seq, step.as_ref()),
            Done::Turn(thread, seq, turn) => self.page.turn(thread, seq, turn),
            Done::Older(thread, page) => {
                self.page.older(thread, *page);
                self.bring_older();
            }
            Done::AppCalled(thread, call, reply) => self.page.app_reply(thread, call, &reply),
            Done::Forgot(id) => {
                self.news = None;
                self.board.link = None;
                self.page.close();
                self.board.index = Shown::default();
                self.copies.forget();
                self.drafts = Drafts::default();
                self.going.clear();
                self.answering.clear();
                let _ = std::fs::remove_file(drafts::file(&self.home));
                self.tell_drafts();
                let _ = std::fs::remove_file(paired_file(&self.home));
                let _ = std::fs::remove_file(key_file(&self.home));
                if let Err(error) = reporting::forget(&self.home) {
                    meh_telemetry::report!(error, "couldn't forget the diagnostics setting");
                }
                self.set_standing(Standing::Unpaired);
                self.reply(id, Ok(Value::Null));
            }
        }
    }

    fn asking<T: serde::Serialize + Send + 'static>(
        &self,
        id: Option<u64>,
        asked: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) {
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let said = match asked.await {
                Ok(value) => json!({"heard": "reply", "id": id, "ok": value}),
                Err(error) => json!({"heard": "reply", "id": id, "error": words(&error)}),
            };
            if id.is_some() || said.get("error").is_some() {
                ear(said.to_string());
            }
        });
    }

    fn ask(&mut self, Asked { id, ask }: Asked) {
        if let Ask::Pair { link, code, name } = ask {
            return self.pair(id, &link, &code, name);
        }
        if let Ask::Theme { theme } = ask {
            self.theme = theme;
            self.dirty = true;
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::PageSaid { said } = ask {
            return self.page_said(said);
        }
        if let Ask::Draft { key, text } = ask {
            if self.drafts.type_in(key, text) {
                self.keep_drafts();
            }
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::InBack = ask {
            self.in_front = false;
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::Covered { on } = ask {
            (self.covered, self.dirty) = (on, true);
            return self.reply(id, Ok(Value::Null));
        }
        if matches!(ask, Ask::InFront) {
            if let Some(link) = &self.board.link {
                link.look_again();
            }
            (self.in_front, self.dirty) = (true, true);
            self.say_its_used();
            return self.reply(id, Ok(Value::Null));
        }
        if matches!(ask, Ask::Leaving) {
            let ear = self.ear.clone();
            meh_telemetry::blocking(move || {
                meh_telemetry::leaving();
                ear(json!({"heard": "reply", "id": id, "ok": null}).to_string());
            });
            return;
        }
        let Some(link) = self.board.link.clone() else {
            return self.reply(id, Err("This phone isn't paired with a gateway yet".into()));
        };
        match ask {
            Ask::Pair { .. }
            | Ask::InFront
            | Ask::InBack
            | Ask::Covered { .. }
            | Ask::Leaving
            | Ask::Theme { .. }
            | Ask::PageSaid { .. }
            | Ask::Draft { .. } => {}
            Ask::Forget => {
                let (paired, done) = (link.paired().clone(), self.done.clone());
                let key = DeviceKey::load_or_create(&key_file(&self.home));
                self.runtime.spawn(async move {
                    if let Ok(key) = key {
                        let gone = tokio::time::timeout(
                            Duration::from_secs(5),
                            forget_this_app(paired, key),
                        );
                        let _ = gone.await;
                    }
                    let _ = done.send(Done::Forgot(id));
                });
            }
            Ask::Open { thread } => {
                self.page.open(&link, thread);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::Close => {
                self.page.close();
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::Join { on } => {
                self.page.set_joined(on);
                self.reply(id, Ok(Value::Null));
            }
            Ask::Say { thread, text } => self.say(id, thread, text),
            Ask::Start { project, text } => self.start(&link, id, project, text),
            Ask::Answer { thread, text } => {
                let question = self
                    .board
                    .index
                    .threads
                    .get(&thread)
                    .and_then(|it| it.summary.question);
                match question {
                    Some(question) => {
                        let answer = Answer {
                            asked: id,
                            thread,
                            text,
                            from_outside: true,
                        };
                        self.answer(&link, question, answer);
                    }
                    None => {
                        self.keep_words(thread, text);
                        let why = "Nothing is waiting for that answer, so it's in the composer";
                        self.reply(id, Err(why.into()));
                    }
                }
            }
            Ask::Blob { thread, blob } => {
                let asked = link.blob(thread, blob);
                self.asking(id, async move {
                    let (mime, bytes) = asked.await?;
                    Ok(json!({"mime": mime, "bytes": STANDARD.encode(bytes)}))
                });
            }
            Ask::Frame { path } => self.frame(&link, id, &path),
            Ask::Jump { typed } => {
                let found: Vec<Value> = sidebar::jump(&self.board.index, &typed, now_ms())
                    .into_iter()
                    .map(|found| {
                        let place = match found.place {
                            sidebar::Place::Thread(thread) => json!({"thread": thread}),
                            sidebar::Place::Project(project) => json!({"project": project}),
                            sidebar::Place::NewThread => json!({"new_thread": true}),
                            sidebar::Place::Settings(page) => json!({"settings": page.name()}),
                            _ => json!({"elsewhere": true}),
                        };
                        let summary = match found.place {
                            sidebar::Place::Thread(thread) => {
                                self.board.index.threads.get(&thread).map(|it| &it.summary)
                            }
                            _ => None,
                        };
                        json!({
                            "place": place,
                            "title": found.title,
                            "detail": found.detail,
                            "icon": found.place.icon(&self.board.index),
                            "state": summary.map(|it| view::state(sidebar::State::of(it))),
                            "working": summary.is_some_and(sidebar::State::is_working),
                        })
                    })
                    .collect();
                self.reply(id, Ok(Value::Array(found)));
            }
            Ask::NewCode => {
                let asked = link.new_code();
                self.asking(id, async move {
                    let code = asked.await?;
                    let invitation = client::invitation(&code.addresses, &code.code);
                    Ok(json!({"code": code.code, "expires_ms": code.expires_ms, "link": invitation}))
                });
            }
            Ask::RemoveDevice { device } => {
                self.show(|board| board.change(vec![Op::DeviceGone { id: device }]));
                self.reply(id, Ok(Value::Null));
            }
        }
    }

    fn frame(&self, link: &Link, id: Option<u64>, path: &str) {
        let found = self
            .page
            .thread
            .and_then(|thread| Some((thread, frames::at(path, thread, self.page.events())?)));
        let Some((thread, frame)) = found else {
            return self.reply(id, Err("There's no such page here".into()));
        };
        self.fence
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .open_to(frame.domains);
        let policy = frames::policy(frame.domains);
        let before = match frame.is_an_agents {
            true => meh_pages::BEFORE_A_SHOWN_PAGE,
            false => "",
        };
        let page = move |html: &[u8]| {
            let whole = STANDARD.encode([before.as_bytes(), html].concat());
            json!({"policy": policy, "bytes": whole})
        };
        match frame.html {
            Data::Text(text) => self.reply(id, Ok(page(text.as_bytes()))),
            Data::Base64(text) => self.reply(
                id,
                STANDARD
                    .decode(text)
                    .map(|html| page(&html))
                    .map_err(|_| "That page is broken".into()),
            ),
            Data::Blob { id: blob, .. } => {
                let asked = link.blob(thread, *blob);
                self.asking(id, async move { Ok(page(&asked.await?.1)) });
            }
        }
    }

    fn page_said(&mut self, said: Value) {
        let Some((thread, said)) = self.page.heard(said) else {
            return;
        };
        let Some(link) = self.board.link.clone() else {
            return;
        };
        match said {
            Said::Answer { question, text } => {
                let answer = Answer {
                    asked: None,
                    thread,
                    text,
                    from_outside: false,
                };
                self.answer(&link, question, answer);
            }
            Said::StartAnyway
            | Said::DontResume
            | Said::StopAndSend
            | Said::EditMessage { .. }
            | Said::RemoveMessage { .. }
            | Said::MoveMessage { .. }
            | Said::CancelWait { .. }
            | Said::Suggestion { .. }
            | Said::StopTask { .. } => {
                if let Some(command) = said.command(self.page.events()) {
                    self.show(|board| board.tell(thread, command));
                }
            }
            Said::Resume | Said::AskToFix { .. } => {
                if let Some(content) = said.message(self.page.events()) {
                    let command = ThreadCommand::Send {
                        id: Some(MessageId::made_at(now_ms())),
                        content,
                        from: None,
                    };
                    self.show(|board| board.tell(thread, command));
                }
            }
            Said::OpenLink { url } => match read_link(&url) {
                Some(thread) => self.go(thread),
                None if said::opens_outside(&url) => {
                    self.tell(json!({"heard": "open_link", "url": url}));
                }
                None => {}
            },
            Said::OpenPanel { name, detail } => match name {
                Opens::Thread => {
                    if let Ok(thread) = detail.parse() {
                        self.go(thread);
                    }
                }
                Opens::Changes | Opens::File | Opens::Page | Opens::Attachment => {
                    self.is_elsewhere("Open that in meh on your computer");
                }
            },
            Said::SignIn => {
                self.is_elsewhere("Sign in on your computer, under Settings, then Profiles");
            }
            Said::UpdateNow => {
                self.is_elsewhere("Update it on your computer, under Settings, then Devices");
            }
            Said::ChangeLimit => {
                self.is_elsewhere("Change it on your computer, under Settings, then Devices");
            }
            Said::Copy { text } => self.tell(json!({"heard": "copy", "text": text})),
            Said::CopyBlock { block } => self.with_block(&link, thread, block, copied),
            Said::SaveBlock { block } => self.with_block(&link, thread, block, saved),
            Said::NeedEvents { after } => self.page.tell_missing(after),
            Said::NeedStep { seq } => {
                let (asked, done) = (link.step(thread, seq), self.done.clone());
                self.runtime.spawn(async move {
                    let step = asked.await.ok().flatten();
                    let _ = done.send(Done::Step(thread, seq, step));
                });
            }
            Said::NeedTurn { seq } => {
                let (asked, done) = (link.turn(thread, seq), self.done.clone());
                self.runtime.spawn(async move {
                    let turn = asked.await.ok().flatten();
                    let _ = done.send(Done::Turn(thread, seq, turn));
                });
            }
            Said::App {
                id,
                block,
                method,
                params,
            } => {
                let called = for_thread::App {
                    seq: block.seq,
                    index: block.index,
                    method,
                    params,
                };
                let (asked, done) = (link.app(thread, called), self.done.clone());
                self.runtime.spawn(async move {
                    let reply = asked.await.map_err(|error| words(&error));
                    let _ = done.send(Done::AppCalled(thread, id, reply));
                });
            }
            Said::Queues { on } => self.tell(json!({"heard": "queues", "on": on})),
            Said::Broke { kind, error, stack } => said::broke(&kind, &error, &stack),
            Said::SendNow { .. }
            | Said::TakeBack { .. }
            | Said::Drawn { .. }
            | Said::Place { .. }
            | Said::Key { .. }
            | Said::Released { .. }
            | Said::Closable { .. }
            | Said::State { .. }
            | Said::System { .. }
            | Said::Pressed
            | Said::Entered => {}
        }
    }

    fn go(&self, thread: ThreadId) {
        if self.board.index.threads.contains_key(&thread) {
            self.tell(json!({"heard": "go", "thread": thread}));
        }
    }

    fn is_elsewhere(&self, words: &str) {
        self.tell(json!({"heard": "trouble", "text": words}));
    }

    fn with_block(
        &self,
        link: &Link,
        thread: ThreadId,
        at: BlockRef,
        then: fn(&Block, Vec<u8>) -> Value,
    ) {
        let Some(block) = self.page.block(at).cloned() else {
            return;
        };
        let asked = blocks::bytes(block.clone(), &self.copies, link, thread);
        let ear = self.ear.clone();
        self.runtime.spawn(async move {
            let said = match asked.await {
                Ok(bytes) => then(&block, bytes),
                Err(error) => json!({"heard": "trouble", "text": words(&error)}),
            };
            ear(said.to_string());
        });
    }

    fn summary_of(&self, thread: ThreadId) -> Option<Summary> {
        if self.page.thread == Some(thread)
            && let Some(summary) = self.page.summary()
        {
            return Some(summary.clone());
        }
        self.board
            .index
            .threads
            .get(&thread)
            .map(|listed| listed.summary.clone())
    }

    fn say(&mut self, id: Option<u64>, thread: ThreadId, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return self.reply(id, Ok(Value::Null));
        }
        if self.page.has_question(thread) {
            if self.answering.get(&thread).is_some_and(|it| it.on_its_way) {
                return self.reply(id, Ok(json!({"answered": true})));
            }
            if !self.page.is_shown() {
                return self.reply(
                    id,
                    Err("This thread is still loading. Try again in a moment".into()),
                );
            }
            let answering = Answering {
                typed: text.clone(),
                question: None,
                on_its_way: false,
            };
            self.answering.insert(thread, answering);
            self.page.reply(&text);
            return self.reply(id, Ok(json!({"answered": true})));
        }
        let Some(summary) = self.summary_of(thread) else {
            return self.reply(id, Err("That thread isn't there any more".into()));
        };
        let sending = self.drafts.sending(thread, text, summary.seq, now_ms());
        self.keep_drafts();
        self.tell_draft(&thread.to_string(), "");
        for outgoing in sending {
            self.page
                .sends(thread, &summary, outgoing.message, outgoing.text);
        }
        self.send_next();
        self.reply(id, Ok(json!({"answered": false})));
    }

    fn start(&mut self, link: &Link, id: Option<u64>, project: ProjectId, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return self.reply(id, Err("Say what it should do first".into()));
        }
        let index = &self.board.index;
        let new = || {
            let usual = compose::Start::usual(index, project, None);
            let profile = usual.profile?;
            Some(StartThread {
                id: ThreadId::made_at(now_ms()),
                on: usual.on.unwrap_or(Where::Anywhere),
                project,
                profile,
                choice: compose::choice(index, project, profile, &[]),
                content: vec![Block::Text { text: text.clone() }],
                parent: None,
                sender: None,
                title: None,
                notes: Notes::new(),
            })
        };
        let Some(start) = self.drafts.starts(project, &text, new) else {
            return self.reply(
                id,
                Err(
                    "No profile can start threads in this project. Add one on your computer".into(),
                ),
            );
        };
        self.keep_drafts();
        let thread = start.id;
        let (asked, done) = (link.start_thread(start), self.done.clone());
        self.runtime.spawn(async move {
            let _ = done.send(Done::Started(id, thread, asked.await.map(drop)));
        });
    }

    fn pair(&mut self, id: Option<u64>, link: &str, code: &str, name: String) {
        let Some((addresses, beside)) = client::read_invitation(link) else {
            return self.reply(
                id,
                Err("Paste the link from Add device on your computer".into()),
            );
        };
        let typed = code.trim().to_uppercase();
        let code = if typed.is_empty() {
            beside
        } else {
            typed.parse::<Code>().ok()
        };
        let Some(code) = code else {
            return self.reply(
                id,
                Err("A code is six letters and numbers, such as K7Q4M2".into()),
            );
        };
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let key = DeviceKey::generate();
            let device = DeviceId::made_at(now_ms());
            let mut last = "Nothing answered at that address".to_owned();
            for address in addresses {
                let introduction = Introduction {
                    id: device,
                    key: key.public(),
                    name: name.clone(),
                    kind: DeviceKind::Phone,
                };
                match client::pair(&address, &code, false, introduction).await {
                    Ok((paired, _)) => {
                        let _ = done.send(Done::Paired(Ok(Box::new((paired, key))), id));
                        return;
                    }
                    Err(error @ ClientError::Unreachable { .. }) => last = words(&error),
                    Err(error) => {
                        let _ = done.send(Done::Paired(Err(words(&error)), id));
                        return;
                    }
                }
            }
            let _ = done.send(Done::Paired(Err(last), id));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{ErrorCode, ThreadNews},
        tls::GatewayCertificate,
    };
    use meh_proto::event::Event;
    use meh_telemetry::Uuid;
    use std::sync::mpsc::{Receiver, channel};

    struct Trial {
        phone: Phone,
        heard: Receiver<String>,
        home: PathBuf,
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    fn trial() -> Trial {
        let home =
            std::env::temp_dir().join(format!("meh-phone-{:032x}", rand::rng().random::<u128>()));
        let (ear, heard) = channel();
        let ear = std::sync::Mutex::new(ear);
        let phone = Phone::start(
            home.clone(),
            Arc::new(move |said| drop(ear.lock().map(|ear| ear.send(said)))),
        )
        .expect("the phone starts");
        Trial { phone, heard, home }
    }

    impl Trial {
        fn hear(&self, kind: &str) -> Value {
            loop {
                let said = self
                    .heard
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap_or_else(|_| panic!("never heard {kind}"));
                let said: Value = serde_json::from_str(&said).expect("JSON");
                if said["heard"] == kind {
                    return said;
                }
            }
        }

        fn answer_to(&self, asked: Value) -> Value {
            self.phone.ask(&asked.to_string());
            loop {
                let said = self.hear("reply");
                if said["id"] == asked["id"] {
                    return said;
                }
            }
        }
    }

    #[test]
    fn a_new_phone_is_unpaired() {
        let trial = trial();
        let said = trial.hear("standing");
        assert_eq!(said["standing"], "unpaired");
        assert_eq!(said["gateway"], Value::Null);
    }

    #[test]
    fn asking_before_pairing_says_why() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 1, "ask": "close"}));
        assert_eq!(said["error"], "This phone isn't paired with a gateway yet");
    }

    #[test]
    fn the_theme_can_change_before_pairing() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 2, "ask": "theme", "theme": "light"}));
        assert_eq!(said["ok"], Value::Null);
        assert_eq!(said["error"], Value::Null);
    }

    #[test]
    fn an_odd_ask_is_answered() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 3, "ask": "fly"}));
        let error = said["error"].as_str().expect("an error");
        assert!(error.starts_with("the app asked something odd"), "{error}");
    }

    #[test]
    fn pairing_says_what_to_paste() {
        let trial = trial();
        let said =
            trial.answer_to(json!({"id": 4, "ask": "pair", "link": "K7Q4M2", "name": "phone"}));
        assert_eq!(
            said["error"],
            "Paste the link from Add device on your computer"
        );
        let said = trial.answer_to(json!({
            "id": 5, "ask": "pair", "link": "https://127.0.0.1:7480/", "code": "abc", "name": "phone"
        }));
        assert_eq!(
            said["error"],
            "A code is six letters and numbers, such as K7Q4M2"
        );
    }

    #[test]
    fn pairing_with_nothing_there_says_where_it_looked() {
        let trial = trial();
        let said = trial.answer_to(json!({
            "id": 6, "ask": "pair", "link": "https://127.0.0.1:9/#K7Q4M2", "name": "phone"
        }));
        let error = said["error"].as_str().expect("an error");
        assert!(error.starts_with("Nothing answered at"), "{error}");
        assert!(!trial.home.join("paired.json").exists());
    }

    struct Bench {
        actor: Actor,
        done: UnboundedReceiver<Done>,
        happened: UnboundedReceiver<Happened>,
        heard: Receiver<String>,
        home: PathBuf,
        _runtime: tokio::runtime::Runtime,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    const NOBODY_LISTENS: &str = "https://127.0.0.1:9/";

    fn bench() -> Bench {
        let name = format!("meh-bench-{:032x}", rand::rng().random::<u128>());
        let home = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&home).expect("a home");
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let (ear, heard) = channel();
        let ear = std::sync::Mutex::new(ear);
        let ear: Ear = Arc::new(move |said| drop(ear.lock().map(|ear| ear.send(said))));
        let (done, finished) = unbounded_channel();
        let certificate = GatewayCertificate::generate()
            .expect("a certificate")
            .fingerprint();
        let key = DeviceKey::generate();
        let paired: Paired = serde_json::from_value(json!({
            "device": DeviceId::made_at(1), "gateway": DeviceId::made_at(1),
            "gateway_key": key.public(), "gateway_name": "gateway",
            "addresses": [NOBODY_LISTENS], "certificate": STANDARD.encode(certificate),
        }))
        .expect("paired");
        let link = Link::new(paired, key, runtime.handle().clone()).expect("a link");
        let copies = Copies::new(COPIES);
        let (mut board, happened) = Board::new();
        board.link = Some(link);
        let actor = Actor {
            fence: Arc::new(Mutex::new(Fence::raise())),
            drafts: Drafts::default(),
            home: home.clone(),
            ear: ear.clone(),
            runtime: runtime.handle().clone(),
            board,
            standing: Standing::Online,
            news: None,
            page: Page::new(ear, "token".into(), copies.clone()),
            copies,
            done,
            going: BTreeMap::new(),
            answering: BTreeMap::new(),
            dirty: false,
            in_front: false,
            covered: false,
            theme: "dark".into(),
        };
        Bench {
            actor,
            done: finished,
            happened,
            heard,
            home,
            _runtime: runtime,
        }
    }

    fn refused(code: ErrorCode) -> ClientError {
        ClientError::Refused {
            code,
            message: "the worker is offline".into(),
        }
    }

    impl Bench {
        fn thread(&mut self, question: Option<QuestionId>) -> ThreadId {
            let thread = ThreadId::made_at(now_ms());
            let project = ProjectId::made_at(1);
            let summary = json!({
                "seq": 1, "title": "Fix the login", "profile": meh_proto::id::ProfileId::made_at(1),
                "choice": {"model": "opus", "effort": null}, "parent": null, "running": false,
                "question": question, "waiting_since_ms": null, "paused_until_ms": null,
                "auto_resume": false, "failed": false, "pr": null,
                "usage": meh_proto::event::Usage::default(), "last_active_ms": 0,
            });
            let listed = meh_link::api::Listed {
                worker: DeviceId::made_at(1),
                project,
                summary: serde_json::from_value(summary).expect("a summary"),
            };
            self.actor
                .board
                .index
                .beneath(|index| index.threads.insert(thread, listed));
            thread
        }

        fn page_of(&self, thread: ThreadId, events: Vec<Event>) -> TurnPage {
            TurnPage {
                summary: self.actor.board.index.threads[&thread].summary.clone(),
                turns: vec![Turn {
                    first: 1,
                    last: 1,
                    events,
                }],
                before: None,
            }
        }

        fn show(&mut self, thread: ThreadId) {
            let link = self.actor.board.link.clone().expect("a link");
            self.actor.page.open(&link, thread);
            self.actor.page.set_up("dark", json!({}));
            self.actor.page.heard(json!({"call": "ready"}));
            let page = Box::new(self.page_of(thread, vec![]));
            let own = self.actor.own().expect("paired");
            self.actor.page.news(ThreadNews::Turns { page }, own);
            self.actor.page.news(ThreadNews::CaughtUp, own);
            self.heard();
        }

        fn ask(&mut self, ask: Value) {
            let mut ask = ask;
            ask["id"] = json!(1);
            self.actor.ask(serde_json::from_value(ask).expect("an ask"));
        }

        fn finishes(&mut self) {
            let finishes = meh_testing::soon(self.done.recv());
            let finished = self._runtime.block_on(finishes).expect("it runs");
            self.actor.finished(finished);
        }

        fn heard(&self) -> Vec<Value> {
            let heard = self.heard.try_iter();
            heard
                .map(|said| serde_json::from_str(&said).expect("JSON"))
                .collect()
        }

        fn typed(&self, key: &str) -> Option<&str> {
            self.actor.drafts.typed.get(key).map(String::as_str)
        }

        fn say(&mut self, thread: ThreadId, text: &str) {
            let draft = json!({"ask": "draft", "key": thread, "text": text});
            self.ask(draft);
            self.ask(json!({"ask": "say", "thread": thread, "text": text}));
        }

        fn make_late(&mut self) {
            for outgoing in &mut self.actor.drafts.outbox {
                outgoing.since_ms = Some(1);
            }
        }

        fn trouble(&self) -> String {
            let heard = self.heard();
            let trouble = heard.iter().find(|said| said["heard"] == "trouble");
            trouble.expect("trouble")["text"]
                .as_str()
                .expect("words")
                .into()
        }
    }

    fn landed(bench: &Bench, id: MessageId) -> Event {
        serde_json::from_value(json!({
            "seq": 1, "at_ms": 1, "kind": "user_message", "id": id,
            "content": [Block::text("One")], "device": bench.actor.own(),
        }))
        .expect("an event")
    }

    #[test]
    fn a_long_thread_opens_at_its_end_and_the_rest_comes_after() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let note = |seq: u64| -> Event {
            serde_json::from_value(
                json!({"seq": seq, "at_ms": seq, "kind": "note", "text": format!("Note {seq}")}),
            )
            .expect("an event")
        };
        let page = |bench: &Bench, seqs: std::ops::RangeInclusive<u64>, before| TurnPage {
            before,
            ..bench.page_of(thread, seqs.map(note).collect())
        };
        bench.show(thread);
        let newest = Box::new(page(&bench, 8..=9, Some(8)));
        let own = bench.actor.own().expect("paired");
        let news = ThreadNews::Turns { page: newest };
        bench.actor.page.news(news, own);
        bench.actor.page.news(ThreadNews::CaughtUp, own);
        let calls = |bench: &Bench, what: &str| -> Vec<String> {
            let heard = bench.heard().into_iter();
            let js = heard.filter_map(|said| said["js"].as_str().map(str::to_owned));
            js.filter(|js| js.starts_with(what)).collect()
        };
        assert!(calls(&bench, "meh.load(")[0].contains("Note 9"));

        assert_eq!(bench.actor.page.wants_older(), Some((thread, 8)));
        assert_eq!(bench.actor.page.wants_older(), None, "it asks once");
        let older = Box::new(page(&bench, 1..=7, None));
        bench.actor.finished(Done::Older(thread, older));
        let came = calls(&bench, "meh.older(");
        assert!(came[0].contains("Note 1") && !came[0].contains("Note 8"));
        assert_eq!(bench.actor.page.wants_older(), None, "that was all");

        bench.actor.finished(Done::Turn(thread, 3, None));
        assert_eq!(calls(&bench, "meh.turn("), ["meh.turn(3,null)"]);
    }

    #[test]
    fn a_message_without_an_answer_stays_in_the_outbox() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.say(thread, "One");
        let message = bench.actor.drafts.outbox[0].message;
        bench.finishes();
        assert_eq!(bench.actor.drafts.outbox.len(), 1);
        assert_eq!(bench.actor.drafts.outbox[0].message, message);
        assert_eq!(bench.typed(&thread.to_string()), None);
        assert!(!bench.heard().iter().any(|said| said["heard"] == "trouble"));
    }

    #[test]
    fn a_new_thread_without_an_answer_is_tried_again_as_the_same_one() {
        let mut bench = bench();
        let project = ProjectId::made_at(1);
        let start: StartThread = serde_json::from_value(json!({
            "id": ThreadId::made_at(1), "on": Where::Anywhere, "project": project,
            "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "opus", "effort": null},
            "content": [{"type": "text", "text": "Fix it"}],
        }))
        .expect("a start");
        let id = start.id;
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
        bench.actor.drafts.starts(project, "Fix it", || Some(start));
        let again = json!({"ask": "start", "project": project, "text": "Fix it"});
        bench.ask(again.clone());
        bench.finishes();
        assert_eq!(bench.typed("new"), Some("Fix it"));
        let drafts = &mut bench.actor.drafts;
        assert_eq!(drafts.starts(project, "Fix it", || None).unwrap().id, id);

        bench.ask(again);
        bench.actor.finished(Done::Started(
            Some(1),
            id,
            Err(refused(ErrorCode::ChangeRefused)),
        ));
        let drafts = &mut bench.actor.drafts;
        assert_eq!(drafts.starts(project, "Fix it", || None), None);
        assert_eq!(bench.typed("new"), Some("Fix it"));
    }

    #[test]
    fn a_thread_that_started_without_an_answer_leaves_the_composer_once_it_shows_up() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let project = ProjectId::made_at(1);
        let start: StartThread = serde_json::from_value(json!({
            "id": thread, "on": Where::Anywhere, "project": project,
            "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "opus", "effort": null},
            "content": [{"type": "text", "text": "Fix it"}],
        }))
        .expect("a start");
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
        bench.actor.drafts.starts(project, "Fix it", || Some(start));
        bench.actor.started();
        assert_eq!(bench.typed("new"), None);
    }

    #[test]
    fn messages_go_one_at_a_time_in_each_thread() {
        let mut bench = bench();
        let (thread, other) = (bench.thread(None), bench.thread(None));
        for (thread, text) in [(thread, "One"), (thread, "Two"), (other, "Elsewhere")] {
            bench.say(thread, text);
        }
        let of = |bench: &Bench, at: usize| bench.actor.drafts.outbox[at].message;
        let (one, two, elsewhere) = (of(&bench, 0), of(&bench, 1), of(&bench, 2));
        let going = BTreeMap::from([(thread, one), (other, elsewhere)]);
        assert_eq!(bench.actor.going, going);
        bench.actor.finished(Done::Sent(thread, one, Ok(())));
        assert_eq!(bench.actor.going[&thread], two);
    }

    #[test]
    fn a_refused_message_comes_back_with_those_after_it_and_keeps_its_id_alone() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let key = thread.to_string();
        bench.say(thread, "One");
        let one = bench.actor.drafts.outbox[0].message;
        let refuse = Done::Sent(thread, one, Err(refused(ErrorCode::Offline)));
        bench.actor.finished(refuse);
        assert_eq!(bench.typed(&key), Some("One"));
        assert_eq!(bench.trouble(), "The worker is offline");
        bench.say(thread, "One");
        assert_eq!(bench.actor.drafts.outbox[0].message, one);
        bench.say(thread, "Two");
        let refuse = Done::Sent(thread, one, Err(refused(ErrorCode::Refused)));
        bench.actor.finished(refuse);
        assert_eq!(bench.typed(&key), Some("One\n\nTwo"));
        assert!(bench.actor.drafts.outbox.is_empty());
    }

    #[test]
    fn a_late_message_offline_comes_back_and_may_have_arrived() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.say(thread, "One");
        bench.finishes();
        bench.make_late();
        bench.actor.standing = Standing::Connecting;
        bench.actor.give_up_late();
        assert_eq!(bench.actor.drafts.outbox.len(), 1);
        bench.actor.standing = Standing::Offline("gone".into());
        bench.actor.give_up_late();
        assert_eq!(bench.typed(&thread.to_string()), Some("One"));
        let trouble = bench.trouble();
        assert!(trouble.contains("“Fix the login”"), "{trouble}");
        assert!(trouble.contains("It may have arrived"), "{trouble}");
    }

    #[test]
    fn a_late_message_is_looked_for_before_it_comes_back() {
        let late = |arrived: bool| {
            let mut bench = bench();
            let thread = bench.thread(None);
            bench.say(thread, "One");
            bench.finishes();
            bench.make_late();
            let message = bench.actor.drafts.outbox[0].message;
            let events = arrived.then(|| landed(&bench, message));
            let log = Copy::from(bench.page_of(thread, events.into_iter().collect()));
            bench
                .actor
                .finished(Done::Looked(thread, Some(Box::new(log))));
            assert!(bench.actor.drafts.outbox.is_empty());
            (bench, thread.to_string())
        };
        let (bench, key) = late(true);
        assert_eq!(bench.typed(&key), None);
        let (bench, key) = late(false);
        assert_eq!(bench.typed(&key), Some("One"));
        let trouble = bench.trouble();
        assert!(trouble.contains("didn't get through"), "{trouble}");
    }

    #[test]
    fn an_answer_stays_in_the_composer_until_the_gateway_has_it() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        let key = thread.to_string();
        bench.show(thread);
        let said = json!({"ask": "page_said", "said": {
            "token": "token", "call": "answer", "thread": thread, "question": question, "text": "Yes"
        }});
        bench.say(thread, "Yes");
        assert_eq!(bench.typed(&key), Some("Yes"));
        bench.ask(said.clone());
        bench.heard();
        bench.ask(json!({"ask": "say", "thread": thread, "text": "Yes"}));
        let replied = |said: &Value| said["js"].as_str().is_some_and(|js| js.contains("reply"));
        assert!(!bench.heard().iter().any(replied), "a second tap waits");
        bench.finishes();
        assert_eq!(bench.typed(&key), Some("Yes"));
        assert!(bench.trouble().contains("may have arrived"));

        bench.say(thread, "Yes");
        assert!(bench.heard().iter().any(replied));
        let answer = Answer {
            asked: None,
            thread,
            text: "Yes".into(),
            from_outside: false,
        };
        bench.actor.finished(Done::Answered(answer, Ok(())));
        assert_eq!(bench.typed(&key), None);
        assert!(bench.heard().iter().any(|said| said["heard"] == "answered"));
    }

    #[test]
    fn a_thread_you_see_is_read_once_and_one_behind_the_sidebar_isnt() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        let is_read = |bench: &mut Bench, seq| {
            bench.actor.board.index.beneath(|index| {
                let listed = index.threads.get_mut(&thread);
                listed.expect("it's there").summary.unread = Some(seq);
            });
            bench.actor.flush();
            !bench.is_unread(thread)
        };
        assert!(!is_read(&mut bench, 1), "the app isn't in front");
        bench.ask(json!({"ask": "covered", "on": true}));
        bench.ask(json!({"ask": "in_front"}));
        assert!(!is_read(&mut bench, 1), "the sidebar is over it");
        bench.ask(json!({"ask": "covered", "on": false}));
        assert!(is_read(&mut bench, 1));
        assert!(is_read(&mut bench, 4), "what came since");
        bench.ask(json!({"ask": "in_back"}));
        assert!(!is_read(&mut bench, 5));
    }

    #[test]
    fn it_keeps_the_gateways_answer_about_reports_until_it_forgets_the_gateway() {
        let mut bench = bench();
        let kept = bench.home.join("diagnostics.json");
        let shares = |share| {
            let mut state = meh_link::shared::State::default();
            state.diagnostics.share = Some(share);
            state.install = Some(Uuid::from_u128(7));
            Told::News(News::State {
                state: Box::new(state),
                newest: None,
            })
        };
        for share in [true, false] {
            bench.actor.told(shares(share));
            let saved = std::fs::read(&kept).expect("it's kept");
            let saved: Value = serde_json::from_slice(&saved).expect("JSON");
            assert_eq!(saved["share"], share);
            assert_eq!(saved["install"], Uuid::from_u128(7).to_string());
        }
        bench.actor.finished(Done::Forgot(None));
        assert!(!kept.exists());
    }

    #[test]
    fn it_says_when_the_gateway_comes_and_goes() {
        let mut bench = bench();
        let went = meh_telemetry::testing::happenings(|| {
            let offline = || Standing::Offline("nothing answered".into());
            bench.actor.set_standing(offline());
            bench.actor.set_standing(Standing::Connecting);
            bench.actor.set_standing(offline());
            bench.actor.set_standing(Standing::Online);
        });
        let went: Vec<_> = went.iter().map(|it| it["event.name"].clone()).collect();
        assert_eq!(went, ["lose the gateway", "reach the gateway"]);
    }

    #[test]
    fn leaving_answers_once_its_reports_are_gone() {
        let trial = trial();
        let said = trial.answer_to(json!({"id": 7, "ask": "leaving"}));
        assert_eq!(said["error"], Value::Null);
    }

    fn showing(bench: &mut Bench, content: &Value) -> ThreadId {
        let thread = bench.thread(None);
        bench.show(thread);
        let event = serde_json::from_value(json!({
            "seq": 1, "at_ms": 1, "kind": "user_message", "id": MessageId::made_at(3),
            "content": content, "device": bench.actor.own(),
        }));
        let page = Box::new(bench.page_of(thread, vec![event.expect("an event")]));
        let own = bench.actor.own().expect("paired");
        bench.actor.page.news(ThreadNews::Turns { page }, own);
        bench.heard();
        thread
    }

    fn says(bench: &mut Bench, thread: ThreadId, said: Value) {
        let mut said = said;
        (said["token"], said["thread"]) = (json!("token"), json!(thread));
        bench.ask(json!({"ask": "page_said", "said": said}));
    }

    #[test]
    fn a_block_you_copy_or_save_reaches_the_phone() {
        let mut bench = bench();
        let content = json!([
            {"type": "text", "text": "cargo test"},
            {"type": "image", "mime": "image/png", "data": {"base64": "aGk="}, "name": "shot"},
        ]);
        let thread = showing(&mut bench, &content);
        let mut does = |call: &str, index: usize| {
            let block = json!({"seq": 1, "index": index});
            says(&mut bench, thread, json!({"call": call, "block": block}));
            let heard = bench.heard.recv_timeout(Duration::from_secs(10));
            serde_json::from_str::<Value>(&heard.expect("it's heard")).expect("JSON")
        };
        let text = json!({"heard": "copy", "text": "cargo test"});
        assert_eq!(does("copyBlock", 0), text);
        let picture = json!({"heard": "copy", "mime": "image/png", "bytes": "aGk="});
        assert_eq!(does("copyBlock", 1), picture);
        let file = json!({"heard": "save", "name": "shot.png", "bytes": "aGk="});
        assert_eq!(does("saveBlock", 1), file);
    }

    #[test]
    fn a_link_opens_outside_or_goes_to_its_thread() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        let other = bench.thread(None);
        let mut opens = |said: Value| {
            says(&mut bench, thread, said);
            bench.heard()
        };
        let link = |url: String| json!({"call": "openLink", "url": url});
        let outside = json!({"heard": "open_link", "url": "https://x.dev"});
        assert_eq!(opens(link("https://x.dev".into())), [outside]);
        assert_eq!(opens(link("file:///etc/passwd".into())), [] as [Value; 0]);
        let goes = json!({"heard": "go", "thread": other});
        let by_link = opens(link(meh_client::link_to(other)));
        assert_eq!(by_link, std::slice::from_ref(&goes));
        let subthread = json!({"call": "openPanel", "name": "thread", "detail": other});
        assert_eq!(opens(subthread), [goes]);
        let gone = ThreadId::made_at(9);
        assert_eq!(opens(link(meh_client::link_to(gone))), [] as [Value; 0]);
    }

    impl Bench {
        fn happens(&mut self) {
            let happens = meh_testing::soon(self.happened.recv());
            let happened = self._runtime.block_on(happens).expect("it runs");
            self.actor.happened(happened);
        }

        fn is_unread(&self, thread: ThreadId) -> bool {
            let threads = &self.actor.board.index.threads;
            threads[&thread].summary.unread.is_some()
        }
    }

    #[test]
    fn a_device_you_remove_is_gone_at_once_and_back_if_that_failed() {
        let mut bench = bench();
        let laptop = DeviceId::made_at(7);
        let device =
            json!({"name": "laptop", "kind": "computer", "key": DeviceKey::generate().public()});
        let device = serde_json::from_value(device).expect("a device");
        let index = &mut bench.actor.board.index;
        index.beneath(|index| index.state.devices.insert(laptop, device));
        bench.ask(json!({"ask": "remove_device", "device": laptop}));
        let is_there = |bench: &Bench| {
            let devices = &bench.actor.board.index.state.devices;
            devices.contains_key(&laptop)
        };
        assert!(!is_there(&bench));
        bench.heard();
        bench.happens();
        assert!(is_there(&bench));
        let trouble = bench.trouble();
        assert_eq!(trouble, "Couldn't change that: can't reach gateway");
    }

    #[test]
    fn what_only_a_computer_can_do_says_so() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        for call in ["signIn", "updateNow", "changeLimit"] {
            says(&mut bench, thread, json!({"call": call}));
            let trouble = bench.trouble();
            assert!(trouble.contains("on your computer"), "{call}: {trouble}");
        }
    }

    #[test]
    fn an_answer_from_a_notification_that_failed_is_in_the_composer() {
        let mut bench = bench();
        let thread = bench.thread(Some(QuestionId::made_at(1)));
        bench.ask(json!({"ask": "answer", "thread": thread, "text": "Yes"}));
        bench.finishes();
        assert_eq!(bench.typed(&thread.to_string()), Some("Yes"));
    }
}
