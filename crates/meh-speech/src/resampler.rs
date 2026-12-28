use std::f64::consts::PI;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
const ZEROS_EACH_SIDE: f64 = 16.0;
const KEEPS_BELOW: f64 = 0.94;

pub struct Resampler {
    step: f64,
    cutoff: f64,
    reach: f64,
    at: f64,
    held: Vec<f32>,
}

impl Resampler {
    pub fn from(samples_per_second: u32) -> Self {
        let step = f64::from(samples_per_second) / f64::from(TARGET_SAMPLE_RATE);
        let cutoff = KEEPS_BELOW * (1.0 / step).min(1.0);
        let reach = ZEROS_EACH_SIDE / cutoff;
        let before = reach.ceil();
        Self {
            step,
            cutoff,
            reach,
            at: before,
            held: vec![0.0; before as usize],
        }
    }

    pub fn convert(&mut self, samples: &[f32]) -> Vec<f32> {
        self.held.extend(samples);
        let mut converted = vec![];
        while self.at + self.reach < self.held.len() as f64 {
            converted.push(self.sample());
            self.at += self.step;
        }
        let done = ((self.at - self.reach).floor().max(0.0) as usize).min(self.held.len());
        self.held.drain(..done);
        self.at -= done as f64;
        converted
    }

    fn sample(&self) -> f32 {
        let first = (self.at - self.reach).ceil().max(0.0) as usize;
        let last = (self.at + self.reach).floor() as usize;
        let sum: f64 = (first..=last)
            .map(|nth| f64::from(self.held[nth]) * self.weight(nth as f64 - self.at))
            .sum();
        sum as f32
    }

    fn weight(&self, away: f64) -> f64 {
        let turn = PI * away * self.cutoff;
        let sinc = if turn == 0.0 { 1.0 } else { turn.sin() / turn };
        let fades = 0.5 + 0.5 * (PI * away / self.reach).cos();
        self.cutoff * sinc * fades
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f64, rate: u32) -> Vec<f32> {
        (0..rate)
            .map(|nth| (2.0 * PI * hertz * f64::from(nth) / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn loudest(samples: &[f32]) -> f32 {
        let middle = samples.len() / 4..samples.len() * 3 / 4;
        samples[middle]
            .iter()
            .fold(0.0, |max, it| max.max(it.abs()))
    }

    fn in_parts(samples: &[f32], rate: u32, part: usize) -> Vec<f32> {
        let mut to = Resampler::from(rate);
        samples.chunks(part).flat_map(|it| to.convert(it)).collect()
    }

    #[test]
    fn speech_keeps_its_pitch_and_loudness_from_any_microphone() {
        for rate in [8_000, 16_000, 44_100, 48_000, 96_000] {
            let heard = in_parts(&tone(1_000.0, rate), rate, 480);
            assert!(
                (15_900..=16_000).contains(&heard.len()),
                "{rate}: {}",
                heard.len()
            );
            assert!((loudest(&heard) - 1.0).abs() < 0.02, "{rate}");
            let expected = tone(1_000.0, TARGET_SAMPLE_RATE);
            for (nth, sample) in heard.iter().enumerate().take(12_000).skip(4_000) {
                assert!((sample - expected[nth]).abs() < 0.02, "{rate} at {nth}");
            }
        }
    }

    #[test]
    fn what_is_too_high_to_keep_does_not_turn_into_noise() {
        let heard = in_parts(&tone(11_000.0, 48_000), 48_000, 480);
        assert!(loudest(&heard) < 0.01, "{}", loudest(&heard));
    }

    #[test]
    fn it_sounds_the_same_whatever_size_the_parts_are() {
        let said = tone(440.0, 44_100);
        let (small, large) = (in_parts(&said, 44_100, 1), in_parts(&said, 44_100, 4_410));
        assert_eq!(small.len(), large.len());
        let same = small.iter().zip(&large).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(same);
    }
}
