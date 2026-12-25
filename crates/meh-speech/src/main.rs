mod microphone;

use anyhow::Context as _;
use meh_proto::speech::{Heard, Order, Trouble};
use meh_speech::{Ear, Sound, without_words};
use microphone::Microphone;
use std::{
    io::{self, BufRead as _, Write as _},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
};

fn main() -> anyhow::Result<()> {
    let model = std::env::args_os().nth(1).map(PathBuf::from);
    let model = model.context("say where the model is")?;
    let (hears, sounds) = channel();
    let (hints, hinted) = channel();
    std::thread::spawn(move || take_orders(&hears, &hints));
    listen(model, &sounds, &hinted)
        .or_else(|error| say(&Heard::Failed(Trouble::Engine(error.to_string()))))
}

fn listen(
    model: PathBuf,
    sounds: &Receiver<Sound>,
    hinted: &Receiver<Vec<String>>,
) -> anyhow::Result<()> {
    let mut ear = Ear::open(model)?;
    let runs_on = ear.runs_on();
    say(&Heard::Ready { runs_on })?;
    while let Some(samples) = ear.follow(sounds, |heard| drop(say(&heard))) {
        let words = hinted.recv()?;
        say(&match without_words(&samples) {
            Some(heard) => heard,
            None => Heard::Text(ear.hear(&samples, &words)?),
        })?;
    }
    Ok(())
}

fn take_orders(hears: &Sender<Sound>, hints: &Sender<Vec<String>>) {
    let (mut open, mut words) = (None, Vec::new());
    for line in io::stdin().lock().lines() {
        let Ok(order) = line.map_err(anyhow::Error::from).and_then(|line| {
            serde_json::from_str::<Order>(&line).with_context(|| format!("can't read {line:?}"))
        }) else {
            return;
        };
        match order {
            Order::Hints(its) => words = its,
            Order::Start if open.is_some() => {}
            Order::Start => match Microphone::open(hears.clone()) {
                Ok(microphone) => {
                    open = Some(microphone);
                    if hints.send(std::mem::take(&mut words)).is_err() {
                        return;
                    }
                }
                Err(trouble) => drop(say(&Heard::Failed(trouble))),
            },
            Order::Stop => {
                if let Some(microphone) = open.take() {
                    microphone.close();
                    if hears.send(Sound::End).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

pub fn say(heard: &Heard) -> anyhow::Result<()> {
    let mut line = serde_json::to_vec(heard)?;
    line.push(b'\n');
    let mut to = io::stdout().lock();
    to.write_all(&line)?;
    Ok(to.flush()?)
}
