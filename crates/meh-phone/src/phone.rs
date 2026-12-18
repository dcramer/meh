#![expect(
    clippy::disallowed_methods,
    reason = "the phone has no Hub, and shows what it is sending from its own Sending"
)]

use crate::{
    drafts::{self, Drafts, Outgoing},
    page::{Heard, Page},
    view,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    apply, compose,
    copies::{Copies, Copy, Limits, OLDER_TURNS},
    holds,
    link::{Following, Link, Network, Told, forget_this_app},
    now_ms, sidebar,
};
use meh_link::{
    api::{Index, News, StartThread, ThreadCommand, TurnPage, Why},
    client::{self, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    shared::{Op, Where},
};
use meh_proto::{
    content::Block,
    event::Step,
    id::{BlobId, DeviceId, MessageId, ProjectId, ThreadId},
    outline::Turn,
    thread::Summary,
};
use rand::RngExt as _;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

const COPIES: Limits = Limits {
    early: 50,
    bytes: 8 << 20,
};

pub type Ear = Arc<dyn Fn(String) + Send + Sync>;

pub struct Phone {
    asks: UnboundedSender<Asked>,
    ear: Ear,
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
    Sent(u64, MessageId, Result<(), String>),
    Resent(MessageId, Result<(), ClientError>),
    Started(Option<u64>, String, Result<Value, String>),
    Forgot(Option<u64>),
    Step(ThreadId, u64, Option<Step>),
    Turn(ThreadId, u64, Option<Turn>),
    Older(ThreadId, Box<TurnPage>),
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
        let network = Network::start()?;
        let (asks, heard) = unbounded_channel();
        let (done, finished) = unbounded_channel();
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let drafts = Drafts::load(&drafts::file(&home));
        let copies = Copies::new(COPIES);
        let actor = Actor {
            drafts,
            home,
            ear: ear.clone(),
            runtime: network.handle(),
            link: None,
            index: Index::default(),
            standing: Standing::Unpaired,
            news: None,
            page: Page::new(ear.clone(), token, copies.clone()),
            copies,
            done,
            dirty: false,
            theme: "dark".into(),
        };
        network.handle().spawn(actor.run(heard, finished));
        Ok(Self {
            asks,
            ear,
            _network: network,
        })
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
    home: PathBuf,
    ear: Ear,
    runtime: Handle,
    link: Option<Link>,
    index: Index,
    standing: Standing,
    news: Option<Following<Told>>,
    page: Page,
    copies: Copies,
    done: UnboundedSender<Done>,
    dirty: bool,
    theme: String,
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
        self.link.as_ref().map(|link| link.paired().device)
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
            self.standing = standing;
            self.tell_standing();
            if online {
                self.resend();
            }
        }
    }

    fn keep_drafts(&self) {
        if let Err(error) = self.drafts.save(&drafts::file(&self.home)) {
            let text = format!("Couldn't keep what you typed: {error}");
            self.tell(json!({"heard": "trouble", "text": text}));
        }
    }

    fn tell_drafts(&self) {
        self.tell(json!({"heard": "drafts", "drafts": self.drafts.typed}));
    }

    fn put_back(&mut self, message: MessageId) {
        if let Some((key, text)) = self.drafts.put_back(message) {
            self.keep_drafts();
            self.tell(json!({"heard": "draft", "key": key, "text": text}));
        }
    }

    fn resend(&self) {
        let Some(link) = self.link.clone() else {
            return;
        };
        for Outgoing {
            thread,
            message,
            text,
        } in self.drafts.outbox.clone()
        {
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
                let _ = done.send(Done::Resent(message, asked.await.map(drop)));
            });
        }
    }

    async fn run(mut self, mut asks: UnboundedReceiver<Asked>, mut done: UnboundedReceiver<Done>) {
        self.tell_drafts();
        self.resume();
        self.tell_standing();
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        loop {
            tokio::select! {
                asked = asks.recv() => match asked {
                    Some(asked) => self.ask(asked),
                    None => return,
                },
                Some(finished) = done.recv() => self.finished(finished),
                Some(told) = next(self.news.as_mut()) => self.told(told),
                Some(news) = next(self.page.following.as_mut()) => {
                    if let Some(own) = self.own() {
                        self.page.news(news, own);
                        self.bring_older();
                    }
                }
                _ = tick.tick(), if self.dirty => self.flush(),
            }
        }
    }

    fn bring_older(&mut self) {
        let Some(link) = self.link.clone() else {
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
        self.tell(view::build(&self.index, own, self.page.thread));
        self.page.set_up(&self.theme, view::names(&self.index, own));
        let thread = self.page.thread;
        let held = |thread| (thread, holds::of(&self.index, thread, now_ms()));
        self.page.set_held(thread.map(held));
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
                self.link = Some(link);
                self.set_standing(Standing::Connecting);
            }
            Err(error) => self.set_standing(Standing::Offline(words(&error))),
        }
    }

    fn told(&mut self, told: Told) {
        match told {
            Told::News(news) => {
                match &news {
                    News::All { .. } => self.set_standing(Standing::Online),
                    News::Alert { thread, why, text } => {
                        let why = match why {
                            Why::NeedsYou => "needs_you",
                            Why::Failed => "failed",
                            Why::Finished => "finished",
                        };
                        let title = self
                            .index
                            .threads
                            .get(thread)
                            .map(|it| it.summary.title.clone());
                        let mut said = json!({"heard": "alert", "thread": thread, "why": why, "text": text, "title": title, "choices": []});
                        let asked = self.link.as_ref().map(|link| link.turns(*thread, None, 2));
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
                if matches!(news, News::All { .. }) {
                    self.copies.try_again();
                }
                apply(&mut self.index, news);
                if let Some(link) = &self.link {
                    self.copies.keep_up(link, &self.index);
                }
                if learns
                    && let Some(link) = &self.link
                    && let Some(addresses) = link.learn(&self.index.state)
                {
                    let mut paired = link.paired().clone();
                    paired.addresses = addresses;
                    self.save(&paired);
                }
                self.dirty = true;
            }
            Told::Offline(why) => self.set_standing(Standing::Offline(why)),
            Told::Refused(why) => self.set_standing(Standing::Removed(why)),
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
                self.index = Index::default();
                self.copies.forget();
                self.connect(paired.clone());
                self.reply(id, Ok(json!({"gateway": paired.gateway_name})));
            }
            Done::Paired(Err(error), id) => self.reply(id, Err(error)),
            Done::Sent(_, message, Ok(())) | Done::Resent(message, Ok(())) => {
                self.drafts.sent(message);
                self.keep_drafts();
            }
            Done::Sent(number, message, Err(error)) => {
                self.page.wasnt_sent(number);
                self.put_back(message);
                self.tell(json!({"heard": "trouble", "text": error}));
            }
            Done::Resent(message, Err(error @ ClientError::Refused { .. })) => {
                self.put_back(message);
                self.tell(json!({"heard": "trouble", "text": words(&error)}));
            }
            Done::Resent(_, Err(_)) => {}
            Done::Started(id, text, answer) => {
                if answer.is_ok() {
                    self.drafts.started(&text);
                    self.keep_drafts();
                }
                self.reply(id, answer);
            }
            Done::Step(thread, seq, step) => self.page.step(thread, seq, step.as_ref()),
            Done::Turn(thread, seq, turn) => self.page.turn(thread, seq, turn),
            Done::Older(thread, page) => {
                self.page.older(thread, *page);
                self.bring_older();
            }
            Done::Forgot(id) => {
                self.news = None;
                self.link = None;
                self.page.close();
                self.index = Index::default();
                self.copies.forget();
                self.drafts = Drafts::default();
                let _ = std::fs::remove_file(drafts::file(&self.home));
                self.tell_drafts();
                let _ = std::fs::remove_file(paired_file(&self.home));
                let _ = std::fs::remove_file(key_file(&self.home));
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
        let Some(link) = self.link.clone() else {
            return self.reply(id, Err("This phone isn't paired with a gateway yet".into()));
        };
        match ask {
            Ask::Pair { .. } | Ask::Theme { .. } | Ask::PageSaid { .. } | Ask::Draft { .. } => {}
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
            Ask::Say { thread, text } => self.say(&link, id, thread, text),
            Ask::Start { project, text } => self.start(&link, id, project, text),
            Ask::Tell { thread, command } => self.asking(id, link.tell_thread(thread, command)),
            Ask::Answer { thread, text } => {
                let question = self
                    .index
                    .threads
                    .get(&thread)
                    .and_then(|it| it.summary.question);
                match question {
                    Some(question) => self.asking(
                        id,
                        link.tell_thread(
                            thread,
                            ThreadCommand::Answer {
                                question,
                                answer: text,
                            },
                        ),
                    ),
                    None => self.reply(id, Err("That question was already answered".into())),
                }
            }
            Ask::Blob { thread, blob } => {
                let asked = link.blob(thread, blob);
                self.asking(id, async move {
                    let (mime, bytes) = asked.await?;
                    Ok(json!({"mime": mime, "bytes": STANDARD.encode(bytes)}))
                });
            }
            Ask::Jump { typed } => {
                let found: Vec<Value> = sidebar::jump(&self.index, &typed, now_ms())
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
                                self.index.threads.get(&thread).map(|it| &it.summary)
                            }
                            _ => None,
                        };
                        json!({
                            "place": place,
                            "title": found.title,
                            "detail": found.detail,
                            "icon": found.place.icon(&self.index),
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
                self.asking(id, link.change(vec![Op::DeviceGone { id: device }]))
            }
        }
    }

    fn page_said(&mut self, said: Value) {
        let Heard::Ask(said) = self.page.heard(said) else {
            return;
        };
        let (Some(link), Some(thread)) = (self.link.clone(), self.page.thread) else {
            return;
        };
        let text = |name: &str| said[name].as_str().unwrap_or_default().to_owned();
        let said_id = said.clone();
        fn id<T: std::str::FromStr>(said: &Value, name: &str) -> Option<T> {
            said[name].as_str().and_then(|id| id.parse().ok())
        }
        let command = match said["call"].as_str().unwrap_or_default() {
            "answer" => id(&said_id, "question").map(|question| ThreadCommand::Answer {
                question,
                answer: text("text"),
            }),
            "startAnyway" => Some(ThreadCommand::StartAnyway),
            "dontResume" => Some(ThreadCommand::DontResume),
            "editMessage" => id(&said_id, "message").map(|message| {
                let words = text("text");
                if words.trim().is_empty() {
                    ThreadCommand::Remove { message }
                } else {
                    ThreadCommand::Edit {
                        message,
                        content: vec![Block::Text { text: words }],
                    }
                }
            }),
            "removeMessage" => {
                id(&said_id, "message").map(|message| ThreadCommand::Remove { message })
            }
            "stopAndSend" => Some(ThreadCommand::Interrupt),
            "cancelWait" => id(&said_id, "wait").map(|wait| ThreadCommand::CancelWait { wait }),
            "suggestion" => id(&said_id, "suggestion").and_then(|suggestion| {
                let act = serde_json::from_value(said["act"].clone()).ok()?;
                Some(ThreadCommand::Suggestion { suggestion, act })
            }),
            "needStep" => {
                let seq = said["seq"].as_u64().unwrap_or_default();
                let (asked, done) = (link.step(thread, seq), self.done.clone());
                self.runtime.spawn(async move {
                    let step = asked.await.ok().flatten();
                    let _ = done.send(Done::Step(thread, seq, step));
                });
                None
            }
            "needTurn" => {
                let seq = said["seq"].as_u64().unwrap_or_default();
                let (asked, done) = (link.turn(thread, seq), self.done.clone());
                self.runtime.spawn(async move {
                    let turn = asked.await.ok().flatten();
                    let _ = done.send(Done::Turn(thread, seq, turn));
                });
                None
            }
            "copyBlock" => {
                let block = &said["block"];
                let found = self.page.block_text(
                    block["seq"].as_u64().unwrap_or_default(),
                    block["index"].as_u64().unwrap_or_default() as usize,
                );
                if let Some(text) = found {
                    self.tell(json!({"heard": "said", "said": {"call": "copy", "text": text}}));
                }
                None
            }
            "broke" | "place" | "state" | "pressed" | "entered" | "dragged" | "drawn" | "key"
            | "system" => None,
            _ => {
                self.tell(json!({"heard": "said", "said": said}));
                None
            }
        };
        if let Some(command) = command {
            if matches!(command, ThreadCommand::Answer { .. }) {
                self.tell(json!({"heard": "answered", "thread": thread}));
            }
            self.asking(None, link.tell_thread(thread, command));
        }
    }

    fn summary_of(&self, thread: ThreadId) -> Option<Summary> {
        if self.page.thread == Some(thread)
            && let Some(summary) = self.page.summary()
        {
            return Some(summary.clone());
        }
        self.index
            .threads
            .get(&thread)
            .map(|listed| listed.summary.clone())
    }

    fn say(&mut self, link: &Link, id: Option<u64>, thread: ThreadId, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return self.reply(id, Ok(Value::Null));
        }
        if self.page.has_question(thread) {
            if self.drafts.type_in(thread.to_string(), String::new()) {
                self.keep_drafts();
            }
            self.page.reply(&text);
            return self.reply(id, Ok(json!({"answered": true})));
        }
        let Some(summary) = self.summary_of(thread) else {
            return self.reply(id, Err("That thread isn't there any more".into()));
        };
        let message = MessageId::made_at(meh_client::now_ms());
        let number = self.page.sends(thread, &summary, message, text.clone());
        self.drafts.sending(thread, message, text.clone());
        self.keep_drafts();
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
            let sent = asked.await.map(drop).map_err(|error| words(&error));
            let _ = done.send(Done::Sent(number, message, sent));
        });
        self.reply(id, Ok(json!({"answered": false})));
    }

    fn start(&mut self, link: &Link, id: Option<u64>, project: ProjectId, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return self.reply(id, Err("Say what it should do first".into()));
        }
        let usual = compose::Start::usual(&self.index, project, None);
        let Some(profile) = usual.profile else {
            return self.reply(
                id,
                Err(
                    "No profile can start threads in this project. Add one on your computer".into(),
                ),
            );
        };
        let thread = ThreadId::made_at(now_ms());
        let start = StartThread {
            id: thread,
            on: usual.on.unwrap_or(Where::Anywhere),
            project,
            profile,
            choice: compose::choice(&self.index, project, profile, &[]),
            content: vec![Block::Text { text: text.clone() }],
            parent: None,
            sender: None,
            title: None,
        };
        let (asked, done) = (link.start_thread(start), self.done.clone());
        self.runtime.spawn(async move {
            let started = asked
                .await
                .map(|started| json!(started))
                .map_err(|error| words(&error));
            let _ = done.send(Done::Started(id, text, started));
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
}
