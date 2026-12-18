use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const SAMPLES_PER_SECOND: u32 = 16_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Heard {
    Ready { runs_on: String },
    SoFar(String),
    Text(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    Part(Vec<f32>),
    End,
}

impl Sound {
    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let samples = match self {
            Self::Part(samples) if samples.is_empty() => return Ok(()),
            Self::Part(samples) => samples.as_slice(),
            Self::End => &[],
        };
        let count = u32::try_from(samples.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too much at once"))?;
        let mut bytes = Vec::with_capacity(4 + samples.len() * 4);
        bytes.extend(count.to_le_bytes());
        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        to.write_all(&bytes)?;
        to.flush()
    }

    pub fn read(from: &mut impl Read) -> io::Result<Option<Self>> {
        let mut count = [0; 4];
        match from.read(&mut count[..1])? {
            0 => return Ok(None),
            _ => from.read_exact(&mut count[1..])?,
        }
        let wanted = u64::from(u32::from_le_bytes(count)) * 4;
        if wanted == 0 {
            return Ok(Some(Self::End));
        }
        let mut bytes = vec![];
        if from.take(wanted).read_to_end(&mut bytes)? as u64 != wanted {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let (samples, _) = bytes.as_chunks();
        let samples = samples.iter().copied().map(f32::from_le_bytes).collect();
        Ok(Some(Self::Part(samples)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_arrives_in_parts_until_the_app_hangs_up() {
        let said = [Sound::Part(vec![0.5, -1.0]), Sound::End];
        let mut sent = vec![];
        for sound in &said {
            sound.write(&mut sent).unwrap();
        }
        let mut from = sent.as_slice();
        for sound in said {
            assert_eq!(Sound::read(&mut from).unwrap(), Some(sound));
        }
        assert_eq!(Sound::read(&mut from).unwrap(), None);
    }

    #[test]
    fn a_silent_microphone_does_not_end_what_you_say() {
        let mut sent = vec![];
        Sound::Part(vec![]).write(&mut sent).unwrap();
        assert!(sent.is_empty());
    }

    #[test]
    fn half_a_part_is_an_error() {
        let mut sent = vec![];
        Sound::Part(vec![0.5, -1.0]).write(&mut sent).unwrap();
        for cut in [2, 6] {
            let error = Sound::read(&mut &sent[..cut]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof, "{cut}");
        }
    }
}
