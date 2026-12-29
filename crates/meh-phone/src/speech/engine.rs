use super::pause_gate::Gate;
use meh_proto::speech::{Heard, Trouble};
use meh_speech::{Sound, Transcriber, without_words};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

pub trait Hears: Send {
    fn follow(
        &mut self,
        sounds: &Receiver<Sound>,
        tells: &mut dyn FnMut(Heard),
    ) -> Option<Vec<f32>>;
    fn hear(&mut self, samples: &[f32], words: &[String]) -> Result<String, String>;
}

pub type Opens = Box<dyn FnMut(&Path) -> Result<Box<dyn Hears>, String> + Send>;

impl Hears for Transcriber {
    fn follow(
        &mut self,
        sounds: &Receiver<Sound>,
        tells: &mut dyn FnMut(Heard),
    ) -> Option<Vec<f32>> {
        self.follow(sounds, tells)
    }

    fn hear(&mut self, samples: &[f32], words: &[String]) -> Result<String, String> {
        self.hear(samples, words).map_err(|error| error.to_string())
    }
}

pub fn opens_the_model() -> Opens {
    Box::new(|model| match Transcriber::open(model.to_owned()) {
        Ok(ear) => {
            tracing::info!(runs_on = ear.runs_on(), "opened the speech model");
            Ok(Box::new(ear))
        }
        Err(error) => Err(error.to_string()),
    })
}

pub enum Order {
    Listen(Listens),
    Rest,
}

pub struct Listens {
    pub words: Vec<String>,
    pub sounds: Receiver<Sound>,
    pub is_given_up: Arc<AtomicBool>,
    pub loaded: Box<dyn Fn(Duration) + Send>,
    pub tells: Box<dyn FnMut(Heard) + Send>,
}

pub struct Engine {
    pub model: PathBuf,
    pub opens: Opens,
    pub gate: Arc<Gate>,
    pub rests_after: Duration,
    pub ear: Option<Box<dyn Hears>>,
}

impl Engine {
    pub fn run(mut self, orders: &Receiver<Order>) {
        loop {
            let order = match self.ear {
                Some(_) => orders.recv_timeout(self.rests_after),
                None => orders.recv().map_err(RecvTimeoutError::from),
            };
            match order {
                Ok(Order::Listen(mut listens)) => {
                    if let Some(heard) = self.listen(&mut listens) {
                        (listens.tells)(heard);
                    }
                }
                Ok(Order::Rest) | Err(RecvTimeoutError::Timeout) => self.ear = None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    #[tracing::instrument(name = "listen", skip_all, fields(samples))]
    fn listen(&mut self, listens: &mut Listens) -> Option<Heard> {
        if self.gate.is_open() {
            let (was_open, began) = (self.ear.is_some(), Instant::now());
            match self.open() {
                Ok(_) if !was_open => (listens.loaded)(began.elapsed()),
                Ok(_) => {}
                Err(why) => tracing::warn!(why, "can't write along"),
            }
        }
        let samples = match &mut self.ear {
            Some(ear) => ear.follow(&listens.sounds, &mut listens.tells),
            None => collect(&listens.sounds),
        }?;
        tracing::Span::current().record("samples", samples.len());
        if let Some(heard) = without_words(&samples) {
            return Some(heard);
        }
        let gives_up = || listens.is_given_up.load(Ordering::Acquire);
        let mut failed_before = false;
        loop {
            if !self.gate.is_open() {
                self.ear = None;
            }
            let through = self.gate.go_through(gives_up)?;
            let heard = self
                .open()
                .and_then(|ear| ear.hear(&samples, &listens.words));
            let why = match heard {
                Ok(text) => return Some(Heard::Text(text)),
                Err(why) => why,
            };
            tracing::warn!(why, "couldn't turn speech into text");
            self.ear = None;
            if self.gate.stayed_open(&through) {
                if failed_before {
                    return Some(Heard::Failed(Trouble::Engine(why)));
                }
                failed_before = true;
            }
        }
    }

    fn open(&mut self) -> Result<&mut Box<dyn Hears>, String> {
        let ear = match self.ear.take() {
            Some(ear) => ear,
            None => (self.opens)(&self.model)?,
        };
        Ok(self.ear.insert(ear))
    }
}

fn collect(sounds: &Receiver<Sound>) -> Option<Vec<f32>> {
    let mut all = vec![];
    for sound in sounds {
        match sound {
            Sound::Part(samples) => all.extend(samples),
            Sound::End => return Some(all),
        }
    }
    None
}
