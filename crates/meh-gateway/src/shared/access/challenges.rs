use aws_lc_rs::{hmac, rand::SystemRandom};
use std::{
    collections::HashMap,
    io,
    time::{Duration, Instant},
};

const LIFE: Duration = Duration::from_secs(60);
const RANDOM: usize = 32;
const TIME: usize = 8;

pub struct Challenges {
    key: hmac::Key,
    start: Instant,
}

#[derive(Default)]
pub struct Used(HashMap<Vec<u8>, Instant>);

impl Challenges {
    pub fn new() -> io::Result<Self> {
        let key = hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new());
        Ok(Self {
            key: key.map_err(io::Error::other)?,
            start: Instant::now(),
        })
    }

    pub fn make(&self) -> Vec<u8> {
        self.made(LIFE)
    }

    fn made(&self, life: Duration) -> Vec<u8> {
        let until = (self.start.elapsed() + life).as_millis() as u64;
        let mut challenge = rand::random::<[u8; RANDOM]>().to_vec();
        challenge.extend(until.to_be_bytes());
        let tag = hmac::sign(&self.key, &challenge);
        challenge.extend(tag.as_ref());
        challenge
    }

    pub fn is_open(&self, challenge: &[u8]) -> bool {
        let Some((said, tag)) = challenge.split_at_checked(RANDOM + TIME) else {
            return false;
        };
        let until = said[RANDOM..].try_into().map(u64::from_be_bytes);
        let now = self.start.elapsed().as_millis() as u64;
        hmac::verify(&self.key, said, tag).is_ok() && until.is_ok_and(|until| until > now)
    }
}

impl Used {
    pub fn is_new(&mut self, challenge: &[u8]) -> bool {
        self.0.retain(|_, until| *until > Instant::now());
        let until = Instant::now() + LIFE;
        self.0.insert(challenge.to_vec(), until).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_challenge_is_its_makers_and_doesnt_last() {
        let (ours, others) = (Challenges::new().unwrap(), Challenges::new().unwrap());
        let challenge = ours.make();
        assert!(ours.is_open(&challenge));
        assert!(!others.is_open(&challenge));
        assert!(!ours.is_open(&ours.made(Duration::ZERO)));
        for at in 0..challenge.len() {
            let mut changed = challenge.clone();
            changed[at] ^= 1;
            assert!(!ours.is_open(&changed), "{at}");
            assert!(!ours.is_open(&challenge[..at]), "{at}");
        }
    }

    #[test]
    fn a_challenge_works_once() {
        let challenge = Challenges::new().unwrap().make();
        let mut used = Used::default();
        assert!(used.is_new(&challenge));
        assert!(!used.is_new(&challenge));
    }
}
