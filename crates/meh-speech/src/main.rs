use anyhow::Context as _;
use meh_proto::speech::{Heard, Sound};
use std::{
    io::{self, Write as _},
    path::PathBuf,
    sync::mpsc::{Receiver, channel},
};
use transcribe_cpp::{
    Model, ParakeetBufferedStreamOptions, Result, RunOptions, Session, Stream, StreamExtension,
    StreamOptions,
};

const PART_MS: i32 = 560;
const BEFORE_IT_MS: i32 = 5_600;

fn main() -> anyhow::Result<()> {
    let model = std::env::args_os().nth(1).map(PathBuf::from);
    let model = model.context("say where the model is")?;
    let sounds = listen();
    let mut ear = match Ear::open(model) {
        Ok(ear) => ear,
        Err(error) => return say(&Heard::Failed(error.to_string())),
    };
    let runs_on = ear.session.model().backend();
    say(&Heard::Ready { runs_on })?;
    while let Some(samples) = ear.follow(&sounds)? {
        say(&ear.hear(&samples))?;
    }
    Ok(())
}

fn listen() -> Receiver<Sound> {
    let (tells, told) = channel();
    std::thread::spawn(move || {
        let mut from = io::stdin().lock();
        while let Ok(Some(sound)) = Sound::read(&mut from) {
            if tells.send(sound).is_err() {
                return;
            }
        }
    });
    told
}

struct Ear {
    session: Session,
    writes_along: bool,
}

impl Ear {
    fn open(model: PathBuf) -> Result<Self> {
        transcribe_cpp::init_backends_default()?;
        let model = Model::load(model)?;
        Ok(Self {
            session: model.session()?,
            writes_along: model.capabilities()?.supports_streaming,
        })
    }

    fn follow(&mut self, sounds: &Receiver<Sound>) -> anyhow::Result<Option<Vec<f32>>> {
        let mut stream = match self.writes_along.then(|| stream(&mut self.session)) {
            Some(Ok(stream)) => Some(stream),
            Some(Err(error)) => {
                eprintln!("can't write along: {error}");
                None
            }
            None => None,
        };
        let mut all = vec![];
        loop {
            let Ok(first) = sounds.recv() else {
                return Ok(None);
            };
            let written = all.len();
            for sound in std::iter::once(first).chain(sounds.try_iter()) {
                match sound {
                    Sound::Part(samples) => all.extend(samples),
                    Sound::End => return Ok(Some(all)),
                }
            }
            let Some(writes) = &mut stream else { continue };
            match writes.feed(&all[written..]) {
                Ok(update) if update.committed_changed => {
                    say(&Heard::SoFar(writes.text().full.trim().to_owned()))?;
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("stopped writing along: {error}");
                    stream = None;
                }
            }
        }
    }

    fn hear(&mut self, samples: &[f32]) -> Heard {
        if samples.is_empty() {
            return Heard::Text(String::new());
        }
        match self.session.run(samples, &RunOptions::default()) {
            Ok(heard) => Heard::Text(heard.text.trim().to_owned()),
            Err(error) => Heard::Failed(error.to_string()),
        }
    }
}

fn stream(session: &mut Session) -> Result<Stream<'_>> {
    let sizes = ParakeetBufferedStreamOptions {
        left_ms: Some(BEFORE_IT_MS),
        chunk_ms: Some(PART_MS),
        right_ms: Some(PART_MS),
    };
    let options = StreamOptions {
        family: Some(StreamExtension::ParakeetBuffered(sizes)),
        ..Default::default()
    };
    session.stream(&RunOptions::default(), &options)
}

fn say(heard: &Heard) -> anyhow::Result<()> {
    let mut to = io::stdout().lock();
    serde_json::to_writer(&mut to, heard)?;
    to.write_all(b"\n")?;
    Ok(to.flush()?)
}
