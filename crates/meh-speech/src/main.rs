mod ear;
mod microphone;
mod rate;

use anyhow::Context as _;
use ear::Ear;
use meh_proto::speech::{Heard, Order, Trouble};
use microphone::Microphone;
use std::{
    io::{self, BufRead as _, Write as _},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
};

pub enum Sound {
    Part(Vec<f32>),
    End,
}

fn main() -> anyhow::Result<()> {
    let model = std::env::args_os().nth(1).map(PathBuf::from);
    let model = model.context("say where the model is")?;
    let (hears, sounds) = channel();
    std::thread::spawn(move || {
        take_orders(&hears);
        std::process::exit(0);
    });
    listen(model, &sounds).or_else(|error| say(&Heard::Failed(Trouble::Engine(error.to_string()))))
}

fn listen(model: PathBuf, sounds: &Receiver<Sound>) -> anyhow::Result<()> {
    let mut ear = Ear::open(model)?;
    let runs_on = ear.runs_on();
    say(&Heard::Ready { runs_on })?;
    while let Some(samples) = ear.follow(sounds)? {
        let is_silent = samples.iter().all(|sample| *sample == 0.0);
        say(&match (samples.is_empty(), is_silent) {
            (true, _) => Heard::Text(String::new()),
            (_, true) => Heard::Failed(Trouble::OnlySilence),
            _ => Heard::Text(ear.hear(&samples)?),
        })?;
    }
    Ok(())
}

fn take_orders(hears: &Sender<Sound>) {
    let mut open = None;
    for line in io::stdin().lock().lines() {
        let Ok(order) = line.map_err(anyhow::Error::from).and_then(|line| {
            serde_json::from_str::<Order>(&line).with_context(|| format!("can't read {line:?}"))
        }) else {
            return;
        };
        match order {
            Order::Start if open.is_some() => {}
            Order::Start => match Microphone::open(hears.clone()) {
                Ok(microphone) => open = Some(microphone),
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
