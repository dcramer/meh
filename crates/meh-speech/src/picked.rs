use crate::{
    Sound,
    rate::{Rate, SAMPLES_PER_SECOND},
};
use std::sync::mpsc::{Receiver, Sender};

const SAMPLES_PER_LEVEL: usize = SAMPLES_PER_SECOND as usize / 20;
const QUIETEST_DB: f32 = -62.0;
const LOUDEST_DB: f32 = -12.0;

pub struct Picked {
    pub samples: Vec<f32>,
    pub samples_per_second: u32,
}

pub fn pass_on(picked_up: &Receiver<Picked>, hears: &Sender<Sound>, mut tells: impl FnMut(f32)) {
    let mut since_level = vec![];
    let mut rate: Option<(u32, Rate)> = None;
    for picked in picked_up {
        rate.take_if(|(is, _)| *is != picked.samples_per_second);
        let now = picked.samples_per_second;
        let (_, rate) = rate.get_or_insert_with(|| (now, Rate::from(now)));
        let samples = rate.convert(&picked.samples);
        since_level.extend(&samples);
        if since_level.len() >= SAMPLES_PER_LEVEL {
            tells(level(&since_level));
            since_level.clear();
        }
        if hears.send(Sound::Part(samples)).is_err() {
            return;
        }
    }
}

fn level(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|it| it * it).sum::<f32>() / samples.len() as f32;
    let db = 10.0 * power.max(f32::MIN_POSITIVE).log10();
    ((db - QUIETEST_DB) / (LOUDEST_DB - QUIETEST_DB)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn the_level_goes_from_silence_to_loud() {
        assert_eq!(level(&[0.0; 100]), 0.0);
        assert_eq!(level(&[1.0; 100]), 1.0);
        let speech = level(&[0.03; 100]);
        assert!((0.3..0.8).contains(&speech), "{speech}");
    }

    #[test]
    fn a_second_is_a_second_when_another_microphone_takes_over() {
        let ((picks_up, picked_up), (hears, sounds)) = (channel(), channel());
        for samples_per_second in [48_000, 24_000] {
            let samples = vec![0.5; samples_per_second as usize];
            let picked = Picked {
                samples,
                samples_per_second,
            };
            picks_up.send(picked).unwrap();
        }
        drop(picks_up);
        let mut levels = 0;
        pass_on(&picked_up, &hears, |_| levels += 1);
        let heard = sounds.try_iter().map(|sound| match sound {
            Sound::Part(samples) => samples.len(),
            Sound::End => 0,
        });
        let heard: usize = heard.sum();
        assert!((31_800..=32_000).contains(&heard), "{heard}");
        assert_eq!(levels, 2);
    }
}
