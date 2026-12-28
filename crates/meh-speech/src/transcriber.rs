use crate::Sound;
use meh_proto::speech::Heard;
use std::{path::PathBuf, sync::mpsc::Receiver};
use transcribe_cpp::{
    Model, ParakeetBufferedStreamOptions, Result, RunOptions, Session, Stream, StreamExtension,
    StreamOptions,
};

const PART_MS: i32 = 560;
const BEFORE_IT_MS: i32 = 5_600;

pub struct Transcriber {
    session: Session,
    writes_along: bool,
}

impl Transcriber {
    pub fn open(model: PathBuf) -> Result<Self> {
        transcribe_cpp::init_backends_default()?;
        let model = Model::load(model)?;
        Ok(Self {
            session: model.session()?,
            writes_along: model.capabilities()?.supports_streaming,
        })
    }

    pub fn runs_on(&self) -> String {
        self.session.model().backend()
    }

    pub fn follow(
        &mut self,
        sounds: &Receiver<Sound>,
        mut tells: impl FnMut(Heard),
    ) -> Option<Vec<f32>> {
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
                return None;
            };
            let written = all.len();
            for sound in std::iter::once(first).chain(sounds.try_iter()) {
                match sound {
                    Sound::Part(samples) => all.extend(samples),
                    Sound::End => return Some(all),
                }
            }
            let Some(writes) = &mut stream else { continue };
            match writes.feed(&all[written..]) {
                Ok(update) if update.committed_changed => {
                    tells(Heard::SoFar(writes.text().full.trim().to_owned()));
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("stopped writing along: {error}");
                    stream = None;
                }
            }
        }
    }

    pub fn hear(&mut self, samples: &[f32], words: &[String]) -> Result<String> {
        let hinted = RunOptions {
            vocabulary: words.to_vec(),
            ..Default::default()
        };
        let heard = match self.session.run(samples, &hinted) {
            Err(error) if !words.is_empty() => {
                eprintln!("can't listen for your words: {error}");
                self.session.run(samples, &RunOptions::default())
            }
            heard => heard,
        }?;
        Ok(heard.text.trim().to_owned())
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
