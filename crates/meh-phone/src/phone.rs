use crate::{
    drafts::{self, Drafts},
    page::Page,
    speech::Speech,
    starting::Starting,
    view,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    attached::{self, File},
    blocks::{self, Clip},
    board::{Board, Changed, Happened, Notice, Problem},
    compose,
    copies::{Copies, Copy, Limits, OLDER_TURNS},
    fence::Fence,
    folders, frames, holds,
    link::{Following, Link, Network, Told, forget_this_app},
    now_ms,
    outbox::{self, Outbox, Unsent, is_starting},
    read_link,
    said::{self, BlockRef, Opens, Said},
    sidebar,
    words::sentence,
};
use meh_link::{
    api::{News, StartThread, ThreadCommand, TurnPage, Why, for_thread},
    client::{self, ClientError, Paired},
    keys::{DeviceKey, replace_private},
    pairing::{Code, DeviceKind, Introduction},
    place, reporting,
    shared::{Op, Where},
};
use meh_proto::{
    content::{Block, Data},
    event::Step,
    extension::Notes,
    id::{BlobId, DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId},
    outline::Turn,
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

const SAY_ITS_USED: Duration = Duration::from_secs(60);

pub type Ear = Arc<dyn Fn(String) + Send + Sync>;

pub struct Phone {
    asks: UnboundedSender<Asked>,
    ear: Ear,
    fence: Arc<Mutex<Fence>>,
    speech: Speech,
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
    FallsAsleep,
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
        #[serde(default)]
        attached: Vec<File>,
    },
    Compose {
        project: ProjectId,
    },
    RunOn {
        #[serde(default)]
        device: Option<DeviceId>,
    },
    RunAs {
        profile: ProfileId,
    },
    Start {
        project: ProjectId,
        text: String,
        #[serde(default)]
        attached: Vec<File>,
    },
    BeforeArchiving {
        thread: ThreadId,
    },
    Tell {
        thread: ThreadId,
        command: ThreadCommand,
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
        let mut outbox = Outbox::open(outbox::folder(&home));
        let (drafts, moved) = drafts_of(&home, &mut outbox);
        if let Err(error) = moved {
            let text = format!("Couldn't bring over messages that were waiting: {error}");
            ear(json!({"heard": "trouble", "text": text}).to_string());
        }
        let copies = Copies::new(COPIES);
        let fence = Arc::new(Mutex::new(Fence::raise()));
        let (board, happened) = Board::new(outbox);
        let speech = Speech::start(&home, ear.clone(), &network.handle());
        let actor = Actor {
            drafts,
            fence: fence.clone(),
            home,
            ear: ear.clone(),
            runtime: network.handle(),
            board,
            starting: Starting::default(),
            standing: Standing::Unpaired,
            news: None,
            page: Page::new(ear.clone(), token, copies.clone()),
            copies,
            done,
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
            speech,
            _network: network,
        })
    }

    pub fn speech(&self) -> &Speech {
        &self.speech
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
    starting: Starting,
    standing: Standing,
    news: Option<Following<Told>>,
    page: Page,
    copies: Copies,
    done: UnboundedSender<Done>,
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

fn content(attached: &[File], text: &str) -> Result<Vec<Block>, String> {
    let files: Result<Vec<_>, _> = attached.iter().map(File::block).collect();
    Ok(attached::with_text(files?, text))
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

fn drafts_of(home: &Path, outbox: &mut Outbox) -> (Drafts, Result<(), String>) {
    let file = drafts::file(home);
    let mut drafts = Drafts::load(&file);
    let Some(paired) = paired_with(home) else {
        return (drafts, Ok(()));
    };
    let before = drafts.clone();
    let moved = drafts.hand_over(outbox, paired.gateway, now_ms());
    if let Err(error) = &moved {
        meh_telemetry::report!(error, "couldn't move what waited to the outbox");
    }
    if drafts != before
        && let Err(error) = drafts.save(&file)
    {
        meh_telemetry::report!(error, "couldn't forget what moved to the outbox");
    }
    (drafts, moved)
}

fn paired_with(home: &Path) -> Option<Paired> {
    let kept = std::fs::read(paired_file(home)).ok()?;
    serde_json::from_slice(&kept).ok()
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
    match blocks::clip(block, bytes) {
        Clip::Picture { mime, bytes } => {
            json!({"heard": "copy", "mime": mime, "bytes": STANDARD.encode(bytes)})
        }
        Clip::Text(text) => json!({"heard": "copy", "text": text}),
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
        let key = thread.to_string();
        let text = self.drafts.above(&key, words);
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
                Notice::NotSent(thread, _) if self.page.thread == Some(thread) => {}
                Notice::NotSent(_, Problem { what, why, .. }) => {
                    self.tell(json!({"heard": "trouble", "text": format!("{what}. {why}")}));
                }
                Notice::SettingsAreBack => {}
            }
        }
        self.dirty |= self.board.has_changed();
        self.show_unsent();
    }

    fn page_changed(&mut self) {
        let Some(thread) = self.page.thread else {
            return;
        };
        let answered = self.answering.get(&thread).and_then(|it| it.question);
        if answered.is_some_and(|question| self.page.has_answer(question)) {
            self.answer_taken(thread, None);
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
                    self.page.news(news);
                    self.page_changed();
                    self.bring_older();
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
        let showing = sidebar::Showing {
            open: self.page.thread,
            unsent: self.board.outbox().not_sent(),
            ..sidebar::Showing::default()
        };
        self.tell(view::build(&self.board.index, own, &showing));
        if let Some(said) = self.starting.news(&self.board.index) {
            self.tell(said);
        }
        self.page
            .set_up(&self.theme, view::names(&self.board.index, own));
        let thread = self.page.thread;
        let held = |thread| (thread, holds::of(&self.board.index, thread, |_| false));
        self.page.set_held(thread.map(held));
        self.show_unsent();
    }

    fn show_unsent(&mut self) {
        let (Some(thread), Some(link)) = (self.page.thread, &self.board.link) else {
            return;
        };
        let rows = self.board.unsent(thread);
        self.page.set_unsent(thread, rows, self.board.outbox());
        match self.board.index.threads.get(&thread) {
            Some(listed) if is_starting(listed) => {}
            Some(_) => self.page.started(link, thread),
            None => self.page.isnt_there(),
        }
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
        if let Some(paired) = paired_with(&self.home).filter(|_| key_file(&self.home).exists()) {
            self.connect(paired);
        }
    }

    fn save(&self, paired: &Paired) {
        let text = serde_json::to_vec_pretty(paired).map_err(io::Error::other);
        let kept = text.and_then(|text| replace_private(&paired_file(&self.home), &text));
        if let Err(error) = kept {
            meh_telemetry::report!(error, "couldn't keep where the gateway is");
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
                self.board.connects(link);
                self.set_standing(Standing::Connecting);
            }
            Err(error) => self.set_standing(Standing::Offline(words(&error))),
        }
    }

    fn told(&mut self, told: Told) {
        if !matches!(told, Told::News(_)) {
            self.board.is_cut_off();
        }
        match told {
            Told::News(news) => {
                match &news {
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
                self.board.hears(news);
                if learns {
                    self.follow_diagnostics();
                }
                if is_back {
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
            Told::Refused(why) => {
                self.board.was_refused();
                self.set_standing(Standing::Removed(why));
            }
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
                self.board.starts_over();
                self.starting = Starting::default();
                self.copies.forget();
                self.connect(paired.clone());
                self.reply(id, Ok(json!({"gateway": paired.gateway_name})));
            }
            Done::Paired(Err(error), id) => self.reply(id, Err(error)),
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
                self.board.forgets();
                self.starting = Starting::default();
                self.page.close();
                self.copies.forget();
                self.drafts = Drafts::default();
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
        if let Ask::FallsAsleep = ask {
            if !self.in_front {
                self.news = None;
            }
            return self.reply(id, Ok(Value::Null));
        }
        if let Ask::Covered { on } = ask {
            (self.covered, self.dirty) = (on, true);
            return self.reply(id, Ok(Value::Null));
        }
        if matches!(ask, Ask::InFront) {
            if let Some(link) = &self.board.link {
                link.look_again();
                self.news.get_or_insert_with(|| link.follow());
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
            | Ask::FallsAsleep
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
                let listed = self.board.index.threads.get(&thread);
                let starting = listed.filter(|listed| is_starting(listed));
                let starting = starting.map(|listed| listed.summary.clone());
                self.page.open(&link, thread, starting);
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
            Ask::Say {
                thread,
                text,
                attached,
            } => self.say(id, thread, text, &attached),
            Ask::Start {
                project,
                text,
                attached,
            } => self.start(id, project, &text, &attached),
            Ask::Tell { thread, command } => {
                self.show(|board| board.tell(thread, command));
                self.reply(id, Ok(Value::Null));
            }
            Ask::BeforeArchiving { thread } => {
                let index = &self.board.index;
                let asks = folders::before_archiving(index, thread, &[]);
                let asks =
                    asks.map(|it| json!({"title": it.title, "text": it.text, "button": it.button}));
                let open = self.page.thread;
                let leaves = open.and_then(|open| sidebar::project_left(index, open, thread));
                self.reply(id, Ok(json!({"asks": asks, "leaves": leaves})));
            }
            Ask::Compose { project } => {
                self.starting.go_to(&self.board.index, project);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::RunOn { device } => {
                self.starting.run_on(device);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
            Ask::RunAs { profile } => {
                self.starting.run_as(profile);
                self.dirty = true;
                self.reply(id, Ok(Value::Null));
            }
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
        if let Some(changed) = self.board.change_unsent(&said) {
            return self.changed_unsent(changed);
        }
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
                    self.board.write(thread, content);
                    self.send_what_waits();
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

    fn changed_unsent(&mut self, changed: Changed) {
        if changed != Changed::Stays {
            self.page.close();
        }
        match changed {
            Changed::Stays => {}
            Changed::NeverStarted(project) => self.start_over(project),
            Changed::GoesBack(unsent) => self.takes_back(*unsent),
        }
        self.flush();
    }

    fn start_over(&self, project: ProjectId) {
        self.tell(json!({"heard": "start_over", "project": project}));
    }

    fn takes_back(&mut self, unsent: Unsent) {
        let outbox::To::NewThread(start) = &unsent.to else {
            return;
        };
        let texts = unsent.content.iter().filter_map(|block| match block {
            Block::Text { text } => Some(&**text),
            _ => None,
        });
        let words = texts.collect::<Vec<_>>().join("\n\n");
        let typed = self.drafts.above(drafts::NEW, words);
        self.keep_drafts();
        self.tell_draft(drafts::NEW, &typed);
        let attached: Vec<_> = unsent.content.iter().filter_map(File::of).collect();
        if !attached.is_empty() {
            self.tell(json!({"heard": "attached", "key": drafts::NEW, "attached": attached}));
        }
        self.start_over(start.project);
        self.board.went_back(unsent.id);
    }

    fn send_what_waits(&mut self) {
        self.board.send_what_waits();
        self.flush();
    }

    fn send_from(&mut self, key: &str, message: MessageId) {
        self.drafts.type_in(key.to_owned(), String::new());
        if self.board.outbox().is_kept(message) {
            self.keep_drafts();
        }
        self.tell_draft(key, "");
        self.send_what_waits();
    }

    fn say(&mut self, id: Option<u64>, thread: ThreadId, text: String, attached: &[File]) {
        let text = text.trim().to_owned();
        if text.is_empty() && attached.is_empty() {
            return self.reply(id, Ok(Value::Null));
        }
        let listed = self.board.index.threads.get(&thread);
        if listed.is_some_and(is_starting) {
            let why = "This thread hasn't started yet. Give it a second";
            return self.reply(id, Err(why.into()));
        }
        if attached.is_empty() && self.page.has_question(thread) {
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
        let content = match content(attached, &text) {
            Ok(content) => content,
            Err(why) => return self.reply(id, Err(why)),
        };
        let Some(message) = self.board.write(thread, content) else {
            return self.reply(id, Err("That thread isn't there any more".into()));
        };
        self.send_from(&thread.to_string(), message);
        self.reply(id, Ok(json!({"answered": false})));
    }

    fn start(&mut self, id: Option<u64>, project: ProjectId, text: &str, attached: &[File]) {
        let text = text.trim();
        if text.is_empty() && attached.is_empty() {
            return self.reply(id, Err("Say what it should do first".into()));
        }
        let index = &self.board.index;
        let usual = self.starting.in_project(index, project);
        let Some(profile) = usual.profile else {
            let why = "No profile can start threads in this project. Add one on your computer";
            return self.reply(id, Err(why.into()));
        };
        let on = usual.on.unwrap_or(Where::Anywhere);
        let worker = match place::pick(index, project, profile, &on) {
            Ok(worker) => worker,
            Err(why) => return self.reply(id, Err(sentence(&why))),
        };
        let content = match content(attached, text) {
            Ok(content) => content,
            Err(why) => return self.reply(id, Err(why)),
        };
        let start = StartThread {
            id: ThreadId::made_at(now_ms()),
            on,
            project,
            profile,
            choice: compose::choice(index, project, profile, &[]),
            content,
            parent: None,
            sender: None,
            title: None,
            notes: Notes::new(),
        };
        let thread = start.id;
        self.starting = Starting::default();
        if let Some(message) = self.board.start(start, worker) {
            self.send_from(drafts::NEW, message);
        }
        self.reply(id, Ok(json!(thread)));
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
    use meh_link::{api::ThreadNews, tls::GatewayCertificate};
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
        let (mut board, happened) = Board::new(Outbox::open(outbox::folder(&home)));
        board.connects(link);
        board.hears(News::All {
            index: Box::default(),
        });
        let actor = Actor {
            fence: Arc::new(Mutex::new(Fence::raise())),
            drafts: Drafts::default(),
            home: home.clone(),
            ear: ear.clone(),
            runtime: runtime.handle().clone(),
            board,
            starting: Starting::default(),
            standing: Standing::Online,
            news: None,
            page: Page::new(ear, "token".into(), copies.clone()),
            copies,
            done,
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
            self.actor.page.open(&link, thread, None);
            self.actor.page.set_up("dark", json!({}));
            self.actor.page.heard(json!({"call": "ready"}));
            let page = Box::new(self.page_of(thread, vec![]));
            self.actor.page.news(ThreadNews::Turns { page });
            self.actor.page.news(ThreadNews::CaughtUp);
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

        fn last_call(&self, method: &str) -> String {
            let heard = self.heard().into_iter();
            let mut js = heard.filter_map(|said| said["js"].as_str().map(str::to_owned));
            js.rfind(|js| js.starts_with(method)).expect("a call")
        }

        fn gateway(&self) -> DeviceId {
            let link = self.actor.board.link.as_ref();
            link.expect("a link").paired().gateway
        }

        fn can_start(&mut self) -> ProjectId {
            let (own, project) = (self.gateway(), ProjectId::made_at(1));
            let profile = meh_proto::id::ProfileId::made_at(1);
            let info = json!({"online": true, "projects": [project], "profiles": [profile]});
            let shared = json!({
                "name": "Claude", "harness": "claude_code",
                "account": {"type": "subscription", "email": null, "plan": null},
            });
            let device =
                json!({"name": "atlas", "kind": "computer", "key": DeviceKey::generate().public()});
            self.actor.board.index.beneath(|index| {
                let worker = serde_json::from_value(info).expect("a worker");
                index.workers.insert(own, worker);
                let state = &mut index.state;
                let named = serde_json::from_value(json!({
                    "name": "api", "remote": null, "setup": {}, "limits": {}, "servers": {},
                }));
                state.projects.insert(project, named.expect("a project"));
                let shared = serde_json::from_value(shared).expect("a profile");
                state.profiles.insert(profile, shared);
                let device = serde_json::from_value(device).expect("a device");
                state.devices.insert(own, device);
            });
            project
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
        let news = ThreadNews::Turns { page: newest };
        bench.actor.page.news(news);
        bench.actor.page.news(ThreadNews::CaughtUp);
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
    fn what_you_send_is_on_the_page_at_once_and_waits_without_an_answer() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        bench.say(thread, "One");
        assert_eq!(bench.typed(&thread.to_string()), None);
        let sending = bench.last_call("meh.sending(");
        assert!(sending.contains("One") && sending.contains(r#""not_sent":null"#));
        bench.happens();
        assert!(!bench.heard().iter().any(|said| said["heard"] == "trouble"));
        let outbox = Outbox::open(outbox::folder(&bench.home));
        assert_eq!(outbox.waiting(bench.gateway()), 1, "it's on disk");
        assert_eq!(bench.actor.board.waiting(), 1);
    }

    #[test]
    fn a_new_thread_is_there_at_once_and_its_words_come_back() {
        let mut bench = bench();
        let project = bench.can_start();
        bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
        bench.ask(json!({"ask": "start", "project": project, "text": "Fix it"}));
        let heard = bench.heard();
        let reply = heard.iter().find(|said| said["heard"] == "reply");
        assert_eq!(bench.typed("new"), None);
        let thread = heard.last().expect("a reply")["ok"].clone();
        assert!(reply.is_some() && thread.is_string(), "{heard:?}");
        let view = heard.iter().rfind(|said| said["heard"] == "view");
        let title = &view.expect("a view")["threads"][thread.as_str().expect("an ID")]["title"];
        assert_eq!(title, "Fix it");

        let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
        bench.actor.page.heard(json!({"call": "ready"}));
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.actor.flush();
        let sending = bench.last_call("meh.sending(");
        assert!(sending.contains(r#""starts":true"#), "{sending}");
        let message = bench.actor.board.unsent(thread)[0].id;
        bench.happens();
        says(
            &mut bench,
            thread,
            json!({"call": "takeBack", "message": message}),
        );
        assert_eq!(bench.typed("new"), Some("Fix it"));
        let over = json!({"heard": "start_over", "project": project});
        assert!(bench.heard().contains(&over));
        assert!(!bench.actor.board.index.threads.contains_key(&thread));
    }

    #[test]
    fn the_gateway_knows_when_the_phone_sleeps() {
        let mut bench = bench();
        bench.ask(json!({"ask": "in_front"}));
        assert!(bench.actor.news.is_some());
        bench.ask(json!({"ask": "falls_asleep"}));
        assert!(bench.actor.news.is_some(), "it came back in time");
        bench.ask(json!({"ask": "in_back"}));
        assert!(bench.actor.news.is_some(), "it still rings for a while");
        bench.ask(json!({"ask": "falls_asleep"}));
        assert!(bench.actor.news.is_none());
        bench.ask(json!({"ask": "in_front"}));
        assert!(bench.actor.news.is_some());
    }

    #[test]
    fn a_picture_goes_along_with_or_without_words() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        let photo = json!({"name": "photo.jpg", "data": "/9j/"});
        bench.ask(json!({"ask": "say", "thread": thread, "text": " ", "attached": [photo]}));
        let sending = bench.last_call("meh.sending(");
        assert!(sending.contains(r#""mime":"image/jpeg""#), "{sending}");
        let message = bench.actor.board.unsent(thread)[0].id;
        let sent = bench.actor.board.outbox().get(message).expect("it's sent");
        assert_eq!(sent.content.len(), 1, "no empty words beside it");
    }

    #[test]
    fn a_file_comes_back_with_the_words_of_a_thread_that_never_started() {
        let mut bench = bench();
        let project = bench.can_start();
        let file = json!({"name": "notes.md", "data": "aGk="});
        bench.ask(
            json!({"ask": "start", "project": project, "text": "Read this", "attached": [file]}),
        );
        let heard = bench.heard();
        let thread = heard.last().expect("a reply")["ok"].clone();
        let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
        bench.actor.page.heard(json!({"call": "ready"}));
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.actor.flush();
        let message = bench.actor.board.unsent(thread)[0].id;
        bench.happens();
        says(
            &mut bench,
            thread,
            json!({"call": "takeBack", "message": message}),
        );
        let back = json!({"heard": "attached", "key": "new", "attached": [file]});
        assert!(bench.heard().contains(&back));
        assert_eq!(bench.typed("new"), Some("Read this"));
    }

    #[test]
    fn words_stay_on_disk_when_the_message_couldnt_be_kept() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        let folder = outbox::folder(&bench.home);
        std::fs::write(&folder, "a file, so nothing can be kept in it").expect("a file");
        bench.say(thread, "One");
        assert_eq!(bench.typed(&thread.to_string()), None);
        let kept = Drafts::load(&drafts::file(&bench.home));
        assert_eq!(kept.typed[&thread.to_string()], "One");
        bench.happens();
        bench.happens();
        let trouble = bench.trouble();
        assert!(
            trouble.starts_with("Couldn't keep your message"),
            "{trouble}"
        );
    }

    #[test]
    fn a_new_thread_whose_project_is_gone_says_it_isnt_there() {
        let mut bench = bench();
        let project = bench.can_start();
        bench.ask(json!({"ask": "start", "project": project, "text": "Fix it"}));
        let heard = bench.heard();
        let thread = heard.last().expect("a reply")["ok"].clone();
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.actor.flush();
        bench.heard();
        let index = &mut bench.actor.board.index;
        index.beneath(|index| {
            index.state.projects.remove(&project);
            index.threads.clear();
        });
        bench.actor.flush();
        let gone = json!({"heard": "waiting", "thread": thread, "waiting": "gone"});
        assert_eq!(
            bench.heard().iter().filter(|said| **said == gone).count(),
            1
        );
        bench.actor.flush();
        assert!(!bench.heard().contains(&gone), "it's said once");
    }

    #[test]
    fn the_sidebar_isnt_built_again_just_because_something_waits() {
        let mut bench = bench();
        let thread = bench.thread(None);
        bench.show(thread);
        bench.say(thread, "One");
        bench.happens();
        assert!(bench.actor.dirty, "it was tried");
        bench.actor.flush();
        bench.happens();
        assert!(!bench.actor.dirty);
    }

    #[test]
    fn what_an_older_app_left_waiting_is_taken_over_once() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let gateway = bench.gateway();
        let outgoing = json!({"thread": thread, "message": MessageId::made_at(5), "text": "One"});
        let old = json!({"typed": {"new": "Then this"}, "outbox": [outgoing]});
        let file = drafts::file(&bench.home);
        std::fs::write(&file, old.to_string()).expect("the old file");
        let unpaired = |drafts: &Drafts| drafts.typed.len();
        let folder = outbox::folder(&bench.home);
        let waits = |home: &Path| {
            let mut outbox = Outbox::open(folder.clone());
            let (drafts, moved) = drafts_of(home, &mut outbox);
            moved.expect("it could be kept");
            assert_eq!(unpaired(&drafts), 1);
            outbox.waiting(gateway)
        };
        assert_eq!(waits(&bench.home), 0, "it doesn't say for which gateway");
        let link = bench.actor.board.link.clone().expect("a link");
        bench.actor.save(link.paired());
        assert_eq!(waits(&bench.home), 1);
        let left = std::fs::read_to_string(&file).expect("the new file");
        assert_eq!(left, r#"{"typed":{"new":"Then this"}}"#);
        Outbox::open(folder.clone()).forget_all();
        assert_eq!(waits(&bench.home), 0, "it's taken over only once");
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
        bench.actor.page.news(ThreadNews::Turns { page });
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
    fn an_archived_thread_goes_at_once_and_comes_back_if_that_fails() {
        let mut bench = bench();
        let thread = showing(&mut bench, &json!([]));
        bench.heard();
        bench.ask(json!({"ask": "before_archiving", "thread": thread}));
        let heard = bench.heard();
        let said = heard.iter().find(|said| said["heard"] == "reply").unwrap();
        let project = bench.actor.board.index.threads[&thread].project;
        assert_eq!(said["ok"], json!({"asks": null, "leaves": project}));

        let is_archived = |bench: &Bench| sidebar::is_archived(&bench.actor.board.index, thread);
        bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "archive"}}));
        assert!(is_archived(&bench));
        bench.happens();
        assert!(!is_archived(&bench));
        let trouble = bench.trouble();
        assert!(trouble.starts_with("Couldn't archive"), "{trouble}");
    }

    #[test]
    fn a_thread_whose_device_is_off_says_so_or_shows_what_it_has() {
        let mut bench = bench();
        let thread = bench.thread(None);
        let waits = |bench: &Bench| {
            let heard = bench.heard();
            let mut waiting = heard.iter().filter(|said| said["heard"] == "waiting");
            waiting.next_back().expect("it says")["waiting"].clone()
        };
        bench.ask(json!({"ask": "open", "thread": thread}));
        bench.actor.page.news(ThreadNews::Offline);
        assert_eq!(waits(&bench), "offline", "there's nothing to show");
        bench.show(thread);
        bench.actor.page.news(ThreadNews::Offline);
        assert_eq!(waits(&bench), "away", "what was read stays");
        bench.actor.page.news(ThreadNews::CaughtUp);
        assert_eq!(waits(&bench), "no");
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
