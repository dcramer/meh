//! Globally unique, time-ordered IDs (GW13).
//!
//! These are ULIDs: 48 bits of milliseconds, then 80 random bits, written as 26
//! Crockford base32 characters. Any gateway or worker can make one without asking.

use std::{fmt, str::FromStr};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LEN: usize = 26;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not a valid ID")]
pub struct InvalidId;

fn encode(mut value: u128) -> String {
    let mut out = [0u8; LEN];
    for slot in out.iter_mut().rev() {
        *slot = ALPHABET[(value & 31) as usize];
        value >>= 5;
    }
    String::from_utf8(out.to_vec()).expect("the alphabet is ASCII")
}

fn decode(text: &str) -> Result<u128, InvalidId> {
    // 26 characters hold 130 bits, so the first may only carry three.
    if text.len() != LEN || text.as_bytes()[0] > b'7' {
        return Err(InvalidId);
    }
    text.bytes().try_fold(0u128, |acc, byte| {
        let digit = ALPHABET.iter().position(|c| *c == byte).ok_or(InvalidId)?;
        Ok(acc << 5 | digit as u128)
    })
}

fn generate(now_ms: u64) -> u128 {
    (now_ms as u128 & 0xFFFF_FFFF_FFFF) << 80 | rand::random::<u128>() >> 48
}

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u128);

        impl $name {
            pub fn new(now_ms: u64) -> Self {
                Self(generate(now_ms))
            }

            pub fn created_ms(self) -> u64 {
                (self.0 >> 80) as u64
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&encode(self.0))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), encode(self.0))
            }
        }

        impl FromStr for $name {
            type Err = InvalidId;
            fn from_str(text: &str) -> Result<Self, InvalidId> {
                decode(text).map(Self)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = String::deserialize(d)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    )+};
}

ids! {
    /// Anything paired: a computer or an app.
    DeviceId,
    ProjectId,
    ProfileId,
    ConnectorId,
    ThreadId,
    MessageId,
    QuestionId,
    /// Something a thread waits for between turns.
    WaitId,
    /// A large block kept on the worker that made it (TC5).
    BlobId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text_and_keeps_its_time() {
        let id = ThreadId::new(1_797_307_202_000);
        assert_eq!(id.to_string().len(), LEN);
        assert_eq!(id.to_string().parse(), Ok(id));
        assert_eq!(id.created_ms(), 1_797_307_202_000);
    }

    #[test]
    fn text_order_is_time_order() {
        let older = ThreadId::new(1_000);
        let newer = ThreadId::new(2_000);
        assert!(older < newer);
        assert!(older.to_string() < newer.to_string());
    }

    #[test]
    fn rejects_bad_text() {
        for bad in [
            "",
            "short",
            "8ZZZZZZZZZZZZZZZZZZZZZZZZZ",
            "0000000000000000000000000U",
        ] {
            assert_eq!(bad.parse::<ThreadId>(), Err(InvalidId), "{bad}");
        }
    }

    #[test]
    fn does_not_repeat() {
        let ids: std::collections::HashSet<_> = (0..10_000).map(|_| ThreadId::new(1)).collect();
        assert_eq!(ids.len(), 10_000);
    }
}
