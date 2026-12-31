mod config;
mod engine;
mod pause_gate;
mod transcript_edit;

use crate::phone::Ear;
use config::{Choice, Fetch, Pick, Row, has_the_neural_engine_for_it};
use engine::{Engine, Listens, Opens, Order, opens_the_model};
use meh_client::{
    formatting,
    speech::{Listener, Models, Vocabulary, why_not},
};
use meh_link::release::FetchError;
use meh_proto::speech::{Heard, Trouble};
use meh_speech::{AudioChunk, Sound, process_audio};
use pause_gate::Gate;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, WeakUnboundedSender, unbounded_channel},
    task::AbortHandle,
};

const LONGEST: Duration = Duration::from_secs(5 * 60);
const RESTS_AFTER: Duration = Duration::from_secs(60);

pub type YourWords = Arc<Mutex<Vocabulary>>;
type Microphone = Arc<Mutex<Option<mpsc::Sender<AudioChunk>>>>;

pub struct Speech {
    tells: UnboundedSender<News>,
    microphone: Microphone,
    words: YourWords,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "does", rename_all = "snake_case")]
enum Does {
    Pick {
        engine: Pick,
        #[serde(default)]
        anyway: bool,
    },
    DontGet,
    Apple(Apple),
    Neural(Neural),
    Network {
        costs: bool,
    },
    Start {
        talk: u64,
    },
    Stop,
    Cancel,
    NoWords {
        listener: String,
    },
    Front,
    Back,
    Tight,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Apple {
    Missing,
    Getting { percent: u8 },
    Here,
    Failed { why: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Neural {
    On { model: String },
    Loading,
    Here,
    Failed { why: String },
}

enum News {
    Does(Does),
    Heard(u64, Heard),
    TooLong(u64),
    Loaded(u64, Duration),
    Getting(u64, u8),
    Got(u64, Result<(), FetchError>),
}

struct Wish {
    engine: Pick,
    fetch: Fetch,
    costs_are_fine: bool,
}

struct Talk {
    number: u64,
    is_given_up: Arc<AtomicBool>,
}

struct Limits {
    longest: Duration,
    rests_after: Duration,
}

type DownloadFuture = Pin<Box<dyn Future<Output = Result<(), FetchError>> + Send>>;
type Downloader =
    Box<dyn Fn(&Models, Listener, UnboundedSender<News>, u64) -> DownloadFuture + Send>;

fn default_downloader() -> Downloader {
    Box::new(|models, listener, tells, download| {
        let models = models.clone();
        Box::pin(async move {
            models
                .download(listener, move |percent| {
                    let _ = tells.send(News::Getting(download, percent));
                })
                .await
        })
    })
}

fn spawn_download(
    tells: UnboundedSender<News>,
    download: u64,
    label: &'static str,
    task: DownloadFuture,
) -> AbortHandle {
    struct FinishOnDrop {
        tells: Option<UnboundedSender<News>>,
        download: u64,
        label: &'static str,
    }
    impl Drop for FinishOnDrop {
        fn drop(&mut self) {
            if let Some(tells) = self.tells.take() {
                let error = FetchError::Download {
                    url: self.label.to_owned(),
                    error: "download task ended unexpectedly".into(),
                };
                let _ = tells.send(News::Got(self.download, Err(error)));
            }
        }
    }
    tokio::spawn(async move {
        let mut guard = FinishOnDrop {
            tells: Some(tells),
            download,
            label,
        };
        let got = task.await;
        if let Some(tells) = guard.tells.take() {
            let _ = tells.send(News::Got(download, got));
        }
    })
    .abort_handle()
}

impl Speech {
    pub fn start(home: &Path, ear: Ear, runtime: &Handle, words: YourWords) -> Self {
        let limits = Limits {
            longest: LONGEST,
            rests_after: RESTS_AFTER,
        };
        Self::with(
            home,
            (ear, words),
            runtime,
            opens_the_model(),
            default_downloader(),
            limits,
        )
    }

    fn with(
        home: &Path,
        (ear, words): (Ear, YourWords),
        runtime: &Handle,
        opens: Opens,
        downloader: Downloader,
        limits: Limits,
    ) -> Self {
        let models = Models::new(home);
        let (tells, news) = unbounded_channel();
        let gate = Arc::new(Gate::default());
        let (orders, ordered) = mpsc::channel();
        let engine = Engine {
            model: models.path(Listener::NemotronUnified),
            opens,
            gate: gate.clone(),
            rests_after: limits.rests_after,
            ear: None,
        };
        thread::spawn(move || engine.run(&ordered));
        let microphone = Microphone::default();
        let actor = Actor {
            file: Choice::file(home),
            uses: None,
            wish: None,
            has_apple: None,
            nemotron: Listener::NemotronUnified,
            loads_neural: false,
            there: vec![],
            told: Value::Null,
            models,
            downloader,
            ear,
            tells: tells.downgrade(),
            orders,
            gate,
            microphone: microphone.clone(),
            words: words.clone(),
            talk: None,
            longest: limits.longest,
            network_costs: true,
            gets: None,
            downloads: 0,
        };
        runtime.spawn(actor.run(news));
        Self {
            tells,
            microphone,
            words,
        }
    }

    pub fn ask(&self, asked: &str) {
        match serde_json::from_str(asked) {
            Ok(does) => drop(self.tells.send(News::Does(does))),
            Err(error) => {
                meh_telemetry::report!(error, "the app asked something odd about speech");
            }
        }
    }

    pub fn pick_up(&self, samples: &[f32], samples_per_second: u32) {
        let microphone = self
            .microphone
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(microphone) = &*microphone {
            let _ = microphone.send(AudioChunk {
                samples: samples.to_vec(),
                samples_per_second,
            });
        }
    }

    pub fn write(&self, asked: &str) -> Option<String> {
        let write: transcript_edit::Write = serde_json::from_str(asked).ok()?;
        serde_json::to_string(&write.down(&locked(&self.words))).ok()
    }
}

fn locked(words: &YourWords) -> MutexGuard<'_, Vocabulary> {
    words.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Actor {
    file: PathBuf,
    uses: Option<Pick>,
    wish: Option<Wish>,
    has_apple: Option<bool>,
    nemotron: Listener,
    loads_neural: bool,
    there: Vec<Listener>,
    told: Value,
    models: Models,
    downloader: Downloader,
    ear: Ear,
    tells: WeakUnboundedSender<News>,
    orders: mpsc::Sender<Order>,
    gate: Arc<Gate>,
    microphone: Microphone,
    words: YourWords,
    talk: Option<Talk>,
    longest: Duration,
    network_costs: bool,
    gets: Option<AbortHandle>,
    downloads: u64,
}

impl Drop for Actor {
    fn drop(&mut self) {
        self.give_up();
    }
}

impl Actor {
    async fn run(mut self, mut news: UnboundedReceiver<News>) {
        self.resume();
        self.tell_choice();
        while let Some(news) = news.recv().await {
            let is_talk = matches!(news, News::Heard(..));
            self.act(news);
            if !is_talk {
                self.tell_choice();
            }
        }
    }

    fn resume(&mut self) {
        self.look();
        let Choice {
            uses,
            wants,
            loads_neural,
        } = Choice::load(&self.file);
        self.uses = uses;
        self.wish = wants.map(|engine| Wish::new(engine, false));
        self.loads_neural = loads_neural;
        self.settle();
        self.get();
    }

    fn act(&mut self, news: News) {
        match news {
            News::Does(does) => self.does(does),
            News::Heard(number, heard) => {
                if self.talks(number) {
                    self.tell(number, &heard);
                    if matches!(heard, Heard::Text(_) | Heard::Failed(_)) {
                        self.give_up();
                    }
                }
            }
            News::TooLong(number) => {
                if self.talks(number) {
                    self.stop();
                }
            }
            News::Loaded(number, took) => {
                let took = took.as_millis() as u64;
                self.say(number, json!({"loaded_ms": took}));
            }
            News::Getting(download, percent) => {
                if download == self.downloads {
                    self.show(Fetch::Getting(percent));
                }
            }
            News::Got(download, got) => {
                if download == self.downloads {
                    self.gets = None;
                    self.look();
                    if let Err(error) = got {
                        meh_telemetry::report!(error, "couldn't get a speech model");
                        self.show(Fetch::Failed(why_not(&error)));
                    } else {
                        self.settle();
                        self.get();
                    }
                }
            }
        }
    }

    fn does(&mut self, does: Does) {
        match does {
            Does::Pick { engine, anyway } => self.pick(engine, anyway),
            Does::DontGet => {
                self.drop_wish();
                self.remember();
            }
            Does::Apple(apple) => self.hear_of(apple),
            Does::Neural(neural) => self.hear_of_neural(neural),
            Does::Network { costs } => {
                self.network_costs = costs;
                if costs && self.wish.as_ref().is_some_and(|it| !it.costs_are_fine) {
                    self.stop_getting();
                }
                self.get();
            }
            Does::Start { talk } => self.start(talk),
            Does::Stop => self.stop(),
            Does::Cancel => self.give_up(),
            Does::NoWords { listener } => tracing::info!(listener, "heard no words"),
            Does::Front if self.gate.is_open() => {}
            Does::Front => {
                self.gate.open();
                self.stop_getting();
                self.get();
            }
            Does::Back => {
                self.gate.shut();
                self.stop();
                self.rest();
                self.load_neural(false);
            }
            Does::Tight => self.rest(),
        }
    }

    fn rest(&self) {
        let _ = self.orders.send(Order::Rest);
    }

    fn is_ready(&self, engine: Pick) -> bool {
        match engine {
            Pick::Off => true,
            Pick::Apple => self.has_apple == Some(true),
            Pick::Nemotron => {
                let has_loaded = !self.is_neural() || self.uses == Some(engine);
                has_loaded && self.has(engine)
            }
        }
    }

    fn is_neural(&self) -> bool {
        self.nemotron == Listener::NemotronNeural
    }

    fn listener(&self, engine: Pick) -> Option<Listener> {
        (engine == Pick::Nemotron).then_some(self.nemotron)
    }

    fn has(&self, engine: Pick) -> bool {
        self.listener(engine)
            .is_some_and(|it| self.there.contains(&it))
    }

    fn is_offered(&self, engine: Pick) -> bool {
        match engine {
            Pick::Off | Pick::Nemotron => true,
            Pick::Apple => self.has_apple.is_some(),
        }
    }

    fn used(&self) -> Option<Pick> {
        let by_itself = [Some(Pick::Apple), Some(Pick::Nemotron)];
        let mut all = [self.uses].into_iter().chain(by_itself).flatten();
        all.find(|engine| self.is_ready(*engine))
    }

    fn look(&mut self) {
        let all = Listener::ALL.into_iter();
        self.there = all.filter(|it| self.models.has(*it)).collect();
    }

    fn remember(&self) {
        let couldnt_load =
            |wish: &&Wish| matches!(wish.fetch, Fetch::Failed(_)) && self.has(wish.engine);
        let wish = self.wish.as_ref().filter(|wish| !couldnt_load(wish));
        let choice = Choice {
            uses: self.uses,
            wants: wish.map(|wish| wish.engine),
            loads_neural: self.loads_neural,
        };
        if let Err(error) = choice.save(&self.file) {
            meh_telemetry::report!(error, "couldn't remember the speech engine");
        }
    }

    fn pick(&mut self, engine: Pick, anyway: bool) {
        if self.wish.as_ref().is_none_or(|wish| wish.engine != engine) {
            self.drop_wish();
        }
        if engine == Pick::Off {
            self.remove();
        }
        if self.is_ready(engine) {
            self.uses = Some(engine);
        } else {
            let wish = self.wish.get_or_insert(Wish::new(engine, anyway));
            wish.costs_are_fine |= anyway;
            if matches!(wish.fetch, Fetch::Failed(_)) {
                wish.fetch = Fetch::Waits;
            }
            self.get();
        }
        self.remember();
    }

    fn settle(&mut self) {
        let wanted = self.wish.as_ref().map(|wish| wish.engine);
        if let Some(engine) = wanted.filter(|engine| self.is_ready(*engine)) {
            (self.uses, self.wish) = (Some(engine), None);
            self.remember();
        }
    }

    fn drop_wish(&mut self) {
        self.stop_getting();
        let wish = self.wish.take();
        let Some(listener) = wish.and_then(|wish| self.listener(wish.engine)) else {
            return;
        };
        if let Err(error) = self.models.drop_half(listener) {
            meh_telemetry::report!(error, "couldn't remove half a speech model");
        }
    }

    fn show(&mut self, fetch: Fetch) {
        if let Some(wish) = &mut self.wish {
            wish.fetch = fetch;
        }
    }

    fn hear_of(&mut self, apple: Apple) {
        let is_wanted = self
            .wish
            .as_ref()
            .is_some_and(|wish| wish.engine == Pick::Apple && wish.fetch != Fetch::Waits);
        self.has_apple = Some(matches!(apple, Apple::Here));
        match apple {
            Apple::Missing => self.get(),
            Apple::Here => self.settle(),
            Apple::Getting { percent } if is_wanted => self.show(Fetch::Getting(percent)),
            Apple::Failed { why } if is_wanted => self.show(Fetch::Failed(why)),
            Apple::Getting { .. } | Apple::Failed { .. } => {}
        }
    }

    fn hear_of_neural(&mut self, neural: Neural) {
        let nemotron = Some(Pick::Nemotron);
        let is_wanted = self.wish.as_ref().map(|wish| wish.engine) == nemotron;
        if !matches!(neural, Neural::On { .. }) {
            self.load_neural(matches!(neural, Neural::Loading));
        }
        match neural {
            Neural::On { model } => {
                if has_the_neural_engine_for_it(&model) {
                    self.use_neural();
                }
                self.get();
            }
            Neural::Here if is_wanted && self.has(Pick::Nemotron) => {
                (self.uses, self.wish) = (nemotron, None);
                self.remember();
            }
            Neural::Failed { why } if is_wanted || self.used() == nemotron => {
                tracing::warn!(why, "couldn't load the speech model");
                self.fail_neural("It couldn't be loaded".into());
            }
            Neural::Loading | Neural::Here | Neural::Failed { .. } => {}
        }
    }

    fn use_neural(&mut self) {
        let nemotron = Pick::Nemotron;
        let ran_the_other =
            self.uses == Some(nemotron) || self.uses.is_none() && self.has(nemotron);
        self.nemotron = Listener::NemotronNeural;
        if std::mem::take(&mut self.loads_neural) {
            self.fail_neural("It stopped meh while getting ready".into());
        } else if ran_the_other && !self.has(nemotron) {
            self.uses = None;
            self.wish.get_or_insert(Wish::new(nemotron, false));
        }
        self.remember();
        if let Err(error) = self.models.remove_unused(Some(self.nemotron)) {
            meh_telemetry::report!(error, "couldn't remove a speech model");
        }
        self.look();
    }

    fn fail_neural(&mut self, why: String) {
        let nemotron = Pick::Nemotron;
        self.uses = self.uses.filter(|engine| *engine != nemotron);
        let wish = self.wish.get_or_insert(Wish::new(nemotron, false));
        if wish.engine == nemotron {
            wish.fetch = Fetch::Failed(why);
        }
        self.remember();
    }

    fn load_neural(&mut self, loads: bool) {
        if self.loads_neural != loads {
            self.loads_neural = loads;
            self.remember();
        }
    }

    fn remove(&mut self) {
        self.give_up();
        self.rest();
        if let Err(error) = self.models.remove_unused(None) {
            meh_telemetry::report!(error, "couldn't remove a speech model");
        }
        self.look();
    }

    fn stop_getting(&mut self) {
        if let Some(gets) = self.gets.take() {
            gets.abort();
            self.downloads += 1;
        }
    }

    fn get(&mut self) {
        let Some(engine) = self.wish.as_ref().map(|wish| wish.engine) else {
            return;
        };
        let listener = self.listener(engine);
        let is_to_load = self.is_neural() && self.has(engine);
        if self.gets.is_some() || !self.is_offered(engine) {
            return;
        }
        let Some(wish) = &mut self.wish else { return };
        if is_to_load {
            if !matches!(wish.fetch, Fetch::Failed(_)) {
                wish.fetch = Fetch::Preparing;
            }
            return;
        }
        if self.network_costs && !wish.costs_are_fine {
            wish.fetch = Fetch::Waits;
            return;
        }
        if !matches!(wish.fetch, Fetch::Getting(_)) {
            wish.fetch = Fetch::Getting(0);
        }
        let Some(listener) = listener else {
            return;
        };
        let Some(tells) = self.tells.upgrade() else {
            return;
        };
        self.downloads += 1;
        let download = self.downloads;
        let task = (self.downloader)(&self.models, listener, tells.clone(), download);
        self.gets = Some(spawn_download(tells, download, listener.name(), task));
    }

    fn talks(&self, number: u64) -> bool {
        self.talk.as_ref().is_some_and(|talk| talk.number == number)
    }

    fn start(&mut self, number: u64) {
        self.give_up();
        let Some(tells) = self.tells.upgrade() else {
            return;
        };
        if self.is_neural() || !self.has(Pick::Nemotron) {
            let why = Trouble::Engine("the model isn't here".into());
            return self.tell(number, &Heard::Failed(why));
        }
        let is_given_up = Arc::new(AtomicBool::new(false));
        let (picks_up, picked_up) = mpsc::channel();
        let (hears, sounds) = mpsc::channel();
        let (levels, gives_up) = (tells.clone(), is_given_up.clone());
        thread::spawn(move || {
            process_audio(&picked_up, &hears, |level| {
                let _ = levels.send(News::Heard(number, Heard::Level(level)));
            });
            if !gives_up.load(Ordering::Acquire) {
                let _ = hears.send(Sound::End);
            }
        });
        let (too_long, longest) = (tells.downgrade(), self.longest);
        tokio::spawn(async move {
            tokio::time::sleep(longest).await;
            if let Some(tells) = too_long.upgrade() {
                let _ = tells.send(News::TooLong(number));
            }
        });
        let loads = tells.clone();
        let _ = self.orders.send(Order::Listen(Listens {
            words: locked(&self.words).hints(),
            sounds,
            is_given_up: is_given_up.clone(),
            loaded: Box::new(move |took| drop(loads.send(News::Loaded(number, took)))),
            tells: Box::new(move |heard| drop(tells.send(News::Heard(number, heard)))),
        }));
        self.talk = Some(Talk {
            number,
            is_given_up,
        });
        self.listen_to(Some(picks_up));
    }

    fn listen_to(&self, picks_up: Option<mpsc::Sender<AudioChunk>>) {
        *self
            .microphone
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = picks_up;
    }

    fn stop(&self) {
        self.listen_to(None);
    }

    fn give_up(&mut self) {
        if let Some(talk) = self.talk.take() {
            talk.is_given_up.store(true, Ordering::Release);
            self.gate.look_again();
        }
        self.stop();
    }

    fn tell(&self, number: u64, heard: &Heard) {
        let said = match heard {
            Heard::Ready { .. } => return,
            Heard::Level(level) => json!({"level": level}),
            Heard::SoFar(text) => json!({"so_far": text}),
            Heard::Text(text) => json!({"text": text}),
            Heard::Failed(trouble) => match why_nothing(trouble) {
                Some(why) => json!({"failed": why}),
                None => json!({"text": ""}),
            },
        };
        self.say(number, said);
    }

    fn say(&self, number: u64, mut said: Value) {
        said["heard"] = "speech".into();
        said["talk"] = number.into();
        (self.ear)(said.to_string());
    }

    fn tell_choice(&mut self) {
        let said = self.choice();
        if said != self.told {
            (self.ear)(said.to_string());
            self.told = said;
        }
    }

    fn choice(&self) -> Value {
        let used = self.used();
        let wish = self.wish.as_ref();
        let wish = wish.filter(|wish| self.is_offered(wish.engine));
        let fetches = |engine| wish.filter(|it| it.engine == engine).map(|it| &it.fetch);
        let rows = Pick::ALL.into_iter().filter(|it| self.is_offered(*it));
        let rows = rows.map(|engine| {
            let is_used = used == Some(engine);
            let size = self.listener(engine).filter(|_| !self.has(engine));
            let size = size.map(|it| formatting::bytes(it.bytes()));
            Row::new(engine, is_used, size, fetches(engine))
        });
        let offers = if self.has_apple.is_some() {
            Pick::Apple
        } else {
            Pick::Nemotron
        };
        let gets_apple = matches!(fetches(Pick::Apple), Some(Fetch::Getting(_)));
        let is_preparing = fetches(Pick::Nemotron) == Some(&Fetch::Preparing);
        let is_loaded = self.is_neural() && used == Some(Pick::Nemotron);
        json!({
            "heard": "speech_model",
            "engines": rows.collect::<Vec<_>>(),
            "used": used,
            "offers": offers,
            "gets_apple": gets_apple,
            "loads_neural": is_preparing || is_loaded,
            "neural_folder": self.models.path(Listener::NemotronNeural),
            "summary": wish.map(|it| it.fetch.in_a_word())
                .or_else(|| used.map(|it| it.name().to_owned())),
        })
    }
}

impl Wish {
    fn new(engine: Pick, costs_are_fine: bool) -> Self {
        Self {
            engine,
            fetch: Fetch::Waits,
            costs_are_fine,
        }
    }
}

fn why_nothing(trouble: &Trouble) -> Option<String> {
    Some(match trouble {
        Trouble::OnlySilence => return None,
        Trouble::NoMicrophone => "There's no microphone.".into(),
        Trouble::NotAllowed => "meh can't hear you.".into(),
        Trouble::Microphone(why) => format!("Couldn't use the microphone: {why}"),
        Trouble::Engine(why) => format!("Couldn't turn speech into text: {why}"),
    })
}

#[cfg(test)]
mod tests;
