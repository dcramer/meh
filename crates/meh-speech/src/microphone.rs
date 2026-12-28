use crate::say;
use cpal::{
    Data, Error, ErrorKind, FromSample as _, SampleFormat, Stream,
    traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _},
};
use meh_proto::speech::{Heard, Trouble};
use meh_speech::{AudioChunk, Sound, process_audio};
use std::{
    sync::mpsc::{Sender, channel},
    thread::JoinHandle,
};

pub struct Microphone {
    source: Source,
    passes_on: JoinHandle<()>,
}

enum Source {
    Device(Stream),
    #[cfg(debug_assertions)]
    File(file::Plays),
}

impl Microphone {
    pub fn open(hears: Sender<Sound>) -> Result<Self, Trouble> {
        let (picks_up, picked_up) = channel();
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os("MEH_SPEECH_HEARS") {
            let plays = file::Plays::start(path.into(), picks_up)?;
            return Ok(Self {
                source: Source::File(plays),
                passes_on: std::thread::spawn(move || process_audio(&picked_up, &hears, say_level)),
            });
        }
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(Trouble::NoMicrophone)?;
        let config = device.default_input_config().map_err(trouble)?;
        let channels = usize::from(config.channels()).max(1);
        let samples_per_second = config.sample_rate();
        let stream = device
            .build_input_stream_raw(
                config.into(),
                config.sample_format(),
                move |data, _| {
                    let samples = as_one_channel(data, channels);
                    let _ = picks_up.send(AudioChunk {
                        samples,
                        samples_per_second,
                    });
                },
                |error| match error.kind() {
                    ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {
                        eprintln!("the microphone goes on: {error}");
                    }
                    _ => drop(say(&Heard::Failed(trouble(error)))),
                },
                None,
            )
            .map_err(trouble)?;
        stream.play().map_err(trouble)?;
        Ok(Self {
            source: Source::Device(stream),
            passes_on: std::thread::spawn(move || process_audio(&picked_up, &hears, say_level)),
        })
    }

    pub fn close(self) {
        match self.source {
            Source::Device(stream) => drop(stream),
            #[cfg(debug_assertions)]
            Source::File(plays) => plays.stop(),
        }
        let _ = self.passes_on.join();
    }
}

fn trouble(error: Error) -> Trouble {
    match error.kind() {
        ErrorKind::PermissionDenied => Trouble::NotAllowed,
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => Trouble::NoMicrophone,
        _ => Trouble::Microphone(error.to_string()),
    }
}

fn say_level(level: f32) {
    let _ = say(&Heard::Level(level));
}

fn as_one_channel(data: &Data, channels: usize) -> Vec<f32> {
    macro_rules! mix {
        ($($format:ident $sample:ty),* $(,)?) => {
            match data.sample_format() {
                $(SampleFormat::$format => {
                    let samples = data.as_slice::<$sample>().unwrap_or_default();
                    mix(samples, channels, |it| f32::from_sample_(it))
                })*
                _ => vec![],
            }
        };
    }
    mix!(F32 f32, F64 f64, I8 i8, I16 i16, I24 cpal::I24, I32 i32, U8 u8, U16 u16, U32 u32)
}

fn mix<T: Copy>(samples: &[T], channels: usize, read: impl Fn(T) -> f32) -> Vec<f32> {
    samples
        .chunks_exact(channels)
        .map(|together| together.iter().map(|it| read(*it)).sum::<f32>() / channels as f32)
        .collect()
}

#[cfg(debug_assertions)]
mod file {
    use super::*;
    use std::{
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    const HEADER: usize = 44;

    pub struct Plays {
        stops: Arc<AtomicBool>,
        plays: JoinHandle<()>,
    }

    impl Plays {
        pub fn start(path: PathBuf, picks_up: Sender<AudioChunk>) -> Result<Self, Trouble> {
            let read =
                std::fs::read(path).map_err(|error| Trouble::Microphone(error.to_string()))?;
            let (header, sound) = read
                .split_at_checked(HEADER)
                .ok_or_else(|| Trouble::Microphone("no sound in that file".into()))?;
            let rate = u32::from_le_bytes([header[24], header[25], header[26], header[27]]);
            let (samples, _) = sound.as_chunks();
            let samples: Vec<f32> = samples
                .iter()
                .map(|it| f32::from(i16::from_le_bytes(*it)) / 32_768.0)
                .collect();
            let stops = Arc::new(AtomicBool::new(false));
            let told = stops.clone();
            let part = rate as usize / 50;
            let plays = std::thread::spawn(move || {
                let quiet = std::iter::repeat(vec![1e-4; part]);
                for samples in samples.chunks(part).map(<[f32]>::to_vec).chain(quiet) {
                    let picked = AudioChunk {
                        samples,
                        samples_per_second: rate,
                    };
                    if told.load(Ordering::Relaxed) || picks_up.send(picked).is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            Ok(Self { stops, plays })
        }

        pub fn stop(self) {
            self.stops.store(true, Ordering::Relaxed);
            let _ = self.plays.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_channel_of_a_microphone_counts() {
        assert_eq!(mix(&[1.0, 0.0, -1.0, -0.5], 2, |it: f32| it), [0.5, -0.75]);
    }
}
