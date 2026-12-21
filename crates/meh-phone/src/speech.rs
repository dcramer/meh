mod engine;
mod gate;
mod write;

use crate::phone::Ear;
use engine::{Engine, Listens, Opens, Order, opens_the_model};
use gate::Gate;
use meh_client::{
    speech::{Listener, Models, why_not},
    words,
};
use meh_link::{large::part_of, release::FetchError};
use meh_proto::speech::{Heard, Trouble};
use meh_speech::{Picked, Sound, pass_on};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io,
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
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

const LISTENER: Listener = Listener::NemotronUnified;
const LONGEST: Duration = Duration::from_secs(5 * 60);
const RESTS_AFTER: Duration = Duration::from_secs(60);

type Microphone = Arc<Mutex<Option<mpsc::Sender<Picked>>>>;

pub struct Speech {
    tells: UnboundedSender<News>,
    microphone: Microphone,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "does", rename_all = "snake_case")]
enum Does {
    Download {
        #[serde(default)]
        anyway: bool,
    },
    Remove,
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

enum News {
    Does(Does),
    Heard(u64, Heard),
    TooLong(u64),
    Getting(u64, u8),
    Got(u64, Result<(), FetchError>),
}

#[derive(Clone, Debug, PartialEq)]
enum Model {
    Off,
    Waits,
    Getting(u8),
    Here,
    Failed(String),
}

struct Talk {
    number: u64,
    is_given_up: Arc<AtomicBool>,
}

struct Limits {
    longest: Duration,
    rests_after: Duration,
}

impl Speech {
    pub fn start(home: &Path, ear: Ear, runtime: &Handle) -> Self {
        let limits = Limits {
            longest: LONGEST,
            rests_after: RESTS_AFTER,
        };
        Self::with(Models::new(home), ear, runtime, opens_the_model(), limits)
    }

    fn with(models: Models, ear: Ear, runtime: &Handle, opens: Opens, limits: Limits) -> Self {
        let (tells, news) = unbounded_channel();
        let gate = Arc::new(Gate::default());
        let (orders, ordered) = mpsc::channel();
        let engine = Engine {
            model: models.path(LISTENER),
            opens,
            gate: gate.clone(),
            rests_after: limits.rests_after,
            ear: None,
        };
        thread::spawn(move || engine.run(&ordered));
        let microphone = Microphone::default();
        let actor = Actor {
            model: Model::Off,
            models,
            ear,
            tells: tells.downgrade(),
            orders,
            gate,
            microphone: microphone.clone(),
            talk: None,
            longest: limits.longest,
            network_costs: true,
            costs_are_fine: false,
            gets: None,
            downloads: 0,
        };
        runtime.spawn(actor.run(news));
        Self { tells, microphone }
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
            let _ = microphone.send(Picked {
                samples: samples.to_vec(),
                samples_per_second,
            });
        }
    }
}

pub fn write(asked: &str) -> Option<String> {
    let write: write::Write = serde_json::from_str(asked).ok()?;
    serde_json::to_string(&write.down()).ok()
}

struct Actor {
    model: Model,
    models: Models,
    ear: Ear,
    tells: WeakUnboundedSender<News>,
    orders: mpsc::Sender<Order>,
    gate: Arc<Gate>,
    microphone: Microphone,
    talk: Option<Talk>,
    longest: Duration,
    network_costs: bool,
    costs_are_fine: bool,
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
        self.model = if self.models.has(LISTENER) {
            Model::Here
        } else {
            Model::Off
        };
        self.get();
        self.tell_model();
        while let Some(news) = news.recv().await {
            let was = self.model.clone();
            self.hear(news);
            if self.model != was {
                self.tell_model();
            }
        }
    }

    fn hear(&mut self, news: News) {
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
            News::Getting(download, percent) => {
                if download == self.downloads {
                    self.model = Model::Getting(percent);
                }
            }
            News::Got(download, got) => {
                if download == self.downloads {
                    self.gets = None;
                    self.model = match got {
                        Ok(()) => Model::Here,
                        Err(error) => {
                            meh_telemetry::report!(error, "couldn't get a speech model");
                            Model::Failed(why_not(&error))
                        }
                    };
                }
            }
        }
    }

    fn does(&mut self, does: Does) {
        match does {
            Does::Download { anyway } => {
                self.costs_are_fine |= anyway;
                if let Err(error) = self.remember_it_is_wanted() {
                    meh_telemetry::report!(error, "couldn't make room for a speech model");
                    self.model = Model::Failed(error.to_string());
                    return;
                }
                self.get();
            }
            Does::Remove => self.remove(),
            Does::Network { costs } => {
                self.network_costs = costs;
                if costs && !self.costs_are_fine {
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
            }
            Does::Tight => self.rest(),
        }
    }

    fn rest(&self) {
        let _ = self.orders.send(Order::Rest);
    }

    fn remember_it_is_wanted(&self) -> io::Result<()> {
        let part = part_of(&self.models.path(LISTENER));
        if let Some(folder) = part.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let opens = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(part);
        opens.map(drop)
    }

    fn is_wanted(&self) -> bool {
        part_of(&self.models.path(LISTENER)).exists()
    }

    fn remove(&mut self) {
        self.give_up();
        self.rest();
        self.stop_getting();
        self.costs_are_fine = false;
        self.model = match self.models.remove_unused(None) {
            Ok(()) => Model::Off,
            Err(error) => {
                meh_telemetry::report!(error, "couldn't remove a speech model");
                Model::Failed(error.to_string())
            }
        };
    }

    fn stop_getting(&mut self) {
        if let Some(gets) = self.gets.take() {
            gets.abort();
            self.downloads += 1;
        }
    }

    fn get(&mut self) {
        if self.model == Model::Here || self.gets.is_some() || !self.is_wanted() {
            return;
        }
        if self.network_costs && !self.costs_are_fine {
            self.model = Model::Waits;
            return;
        }
        let Some(tells) = self.tells.upgrade() else {
            return;
        };
        self.downloads += 1;
        if !matches!(self.model, Model::Getting(_)) {
            self.model = Model::Getting(0);
        }
        let (download, models) = (self.downloads, self.models.clone());
        let gets = tokio::spawn(async move {
            let percents = tells.clone();
            let got = models.download(LISTENER, move |percent| {
                let _ = percents.send(News::Getting(download, percent));
            });
            let _ = tells.send(News::Got(download, got.await));
        });
        self.gets = Some(gets.abort_handle());
    }

    fn talks(&self, number: u64) -> bool {
        self.talk.as_ref().is_some_and(|talk| talk.number == number)
    }

    fn start(&mut self, number: u64) {
        self.give_up();
        let Some(tells) = self.tells.upgrade() else {
            return;
        };
        if self.model != Model::Here {
            let why = Trouble::Engine("the model isn't here".into());
            return self.tell(number, &Heard::Failed(why));
        }
        let is_given_up = Arc::new(AtomicBool::new(false));
        let (picks_up, picked_up) = mpsc::channel();
        let (hears, sounds) = mpsc::channel();
        let (levels, gives_up) = (tells.clone(), is_given_up.clone());
        thread::spawn(move || {
            pass_on(&picked_up, &hears, |level| {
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
        let _ = self.orders.send(Order::Listen(Listens {
            sounds,
            is_given_up: is_given_up.clone(),
            tells: Box::new(move |heard| drop(tells.send(News::Heard(number, heard)))),
        }));
        self.talk = Some(Talk {
            number,
            is_given_up,
        });
        self.listen_to(Some(picks_up));
    }

    fn listen_to(&self, picks_up: Option<mpsc::Sender<Picked>>) {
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
        let mut said = match heard {
            Heard::Ready { .. } => return,
            Heard::Level(level) => json!({"level": level}),
            Heard::SoFar(text) => json!({"so_far": text}),
            Heard::Text(text) => json!({"text": text}),
            Heard::Failed(trouble) => json!({"failed": why_nothing(trouble)}),
        };
        said["heard"] = "speech".into();
        said["talk"] = number.into();
        (self.ear)(said.to_string());
    }

    fn tell_model(&self) {
        let (state, percent, why) = match &self.model {
            Model::Off => ("off", None, None),
            Model::Waits => ("waits", None, None),
            Model::Getting(percent) => ("getting", Some(percent), None),
            Model::Here => ("here", None, None),
            Model::Failed(why) => ("failed", None, Some(words::sentence(why))),
        };
        let said: Value = json!({
            "heard": "speech_model",
            "state": state,
            "percent": percent,
            "why": why,
            "size": words::bytes(LISTENER.bytes()),
        });
        (self.ear)(said.to_string());
    }
}

fn why_nothing(trouble: &Trouble) -> String {
    match trouble {
        Trouble::NoMicrophone => "There's no microphone.".into(),
        Trouble::NotAllowed => "meh can't hear you.".into(),
        Trouble::OnlySilence => {
            "meh can't hear you. Another app or a call may be using the microphone.".into()
        }
        Trouble::Microphone(why) => format!("Couldn't use the microphone: {why}"),
        Trouble::Engine(why) => format!("Couldn't turn speech into text: {why}"),
    }
}

#[cfg(test)]
mod tests;
