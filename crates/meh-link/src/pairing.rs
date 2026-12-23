use crate::keys::PublicKey;
use base64::{Engine, engine::general_purpose::STANDARD};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use meh_proto::{
    id::DeviceId,
    readable::{as_an_app, in_an_app},
};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{fmt, str::FromStr};

const ALPHABET: &[u8; 31] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
pub const CODE_LEN: usize = 6;
pub const CODE_LIFETIME_MS: u64 = 10 * 60 * 1000;
pub const MAX_TRIES: u8 = 5;

#[derive(Clone, PartialEq, Eq)]
pub struct Code(String);

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum PairError {
    #[error("that isn't a pairing code")]
    BadCode,
    #[error("that code has expired or was already used. Get a new one from the app")]
    Expired,
    #[error("the code didn't match")]
    Mismatch,
}

impl Code {
    pub fn generate() -> Self {
        let pick = |_| loop {
            let byte = rand::random::<u8>() as usize;
            if byte < ALPHABET.len() * 8 {
                return ALPHABET[byte % ALPHABET.len()] as char;
            }
        };
        Self((0..CODE_LEN).map(pick).collect())
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code(…)")
    }
}

impl FromStr for Code {
    type Err = PairError;

    fn from_str(text: &str) -> Result<Self, PairError> {
        let text = text.trim().to_ascii_uppercase();
        let valid = text.len() == CODE_LEN && text.bytes().all(|b| ALPHABET.contains(&b));
        valid.then_some(Self(text)).ok_or(PairError::BadCode)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Computer,
    App,
    Phone,
    Script,
    #[serde(skip_deserializing)]
    Unknown,
}

impl DeviceKind {
    pub fn in_an_app<'de, D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        in_an_app::or(from, Self::Unknown)
    }

    fn if_known<'de, D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        as_an_app(|| Self::in_an_app(from))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Introduction {
    pub id: DeviceId,
    pub key: PublicKey,
    pub name: String,
    #[serde(deserialize_with = "DeviceKind::if_known")]
    pub kind: DeviceKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    pub gateway: DeviceId,
    pub key: PublicKey,
    pub name: String,
    pub you_are: Option<String>,
}

pub type Fingerprint = [u8; 32];

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

impl Serialize for Bytes {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bytes = STANDARD.decode(String::deserialize(d)?);
        bytes.map(Self).map_err(serde::de::Error::custom)
    }
}

fn sides(code: &Code) -> (Password, Identity, Identity) {
    (
        Password::new(code.0.as_bytes()),
        Identity::new(b"meh device"),
        Identity::new(b"meh gateway"),
    )
}

fn proof(
    shared: &[u8],
    side: &str,
    messages: [&[u8]; 2],
    seen: &Fingerprint,
    parts: &[&[u8]],
) -> Hmac<Sha256> {
    let mut key = [0; 32];
    Hkdf::<Sha256>::new(None, shared)
        .expand(format!("meh pairing v1 {side}").as_bytes(), &mut key)
        .expect("32 bytes is a valid length");
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("any key length works");
    for part in messages
        .iter()
        .copied()
        .chain([seen.as_slice()])
        .chain(parts.iter().copied())
    {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("these types always serialize")
}

pub struct Joining {
    spake: Spake2<Ed25519Group>,
    sent: Vec<u8>,
}

pub struct Proving {
    shared: Vec<u8>,
    messages: [Vec<u8>; 2],
    seen: Fingerprint,
    introduction: Vec<u8>,
}

impl Joining {
    pub fn start(code: &Code) -> (Self, Bytes) {
        let (password, device, gateway) = sides(code);
        let (spake, sent) = Spake2::<Ed25519Group>::start_a(&password, &device, &gateway);
        (
            Self {
                spake,
                sent: sent.clone(),
            },
            Bytes(sent),
        )
    }

    pub fn prove(
        self,
        reply: &Bytes,
        seen: Fingerprint,
        introduction: &Introduction,
    ) -> Result<(Proving, Bytes), PairError> {
        let shared = self
            .spake
            .finish(&reply.0)
            .map_err(|_| PairError::Mismatch)?;
        let introduction = json(introduction);
        let messages = [self.sent, reply.0.clone()];
        let mac = proof(
            &shared,
            "device",
            [&messages[0], &messages[1]],
            &seen,
            &[&introduction],
        );
        let bytes = Bytes(mac.finalize().into_bytes().to_vec());
        Ok((
            Proving {
                shared,
                messages,
                seen,
                introduction,
            },
            bytes,
        ))
    }
}

impl Proving {
    pub fn check(self, welcome: &Welcome, confirmation: &Bytes) -> Result<(), PairError> {
        let [first, second] = &self.messages;
        let parts = [self.introduction.as_slice(), &json(welcome)];
        proof(&self.shared, "gateway", [first, second], &self.seen, &parts)
            .verify_slice(&confirmation.0)
            .map_err(|_| PairError::Mismatch)
    }
}

pub struct Offer {
    code: Code,
    expires_ms: u64,
    tries: u8,
    from_device: bool,
}

pub struct Attempt {
    shared: Vec<u8>,
    messages: [Vec<u8>; 2],
}

impl Offer {
    pub fn new(code: Code, now_ms: u64) -> Self {
        Self {
            code,
            expires_ms: now_ms + CODE_LIFETIME_MS,
            tries: 0,
            from_device: false,
        }
    }

    pub fn from_device(code: Code, now_ms: u64) -> Self {
        Self {
            from_device: true,
            ..Self::new(code, now_ms)
        }
    }

    pub fn is_open(&self, now_ms: u64) -> bool {
        now_ms < self.expires_ms && self.tries < MAX_TRIES
    }

    pub fn answer(
        &mut self,
        first: &Bytes,
        from_device: bool,
        now_ms: u64,
    ) -> Result<(Attempt, Bytes), PairError> {
        if !self.is_open(now_ms) || from_device != self.from_device {
            return Err(PairError::Expired);
        }
        self.tries += 1;
        let (password, device, gateway) = sides(&self.code);
        let (spake, reply) = Spake2::<Ed25519Group>::start_b(&password, &device, &gateway);
        let shared = spake.finish(&first.0).map_err(|_| PairError::Mismatch)?;
        let messages = [first.0.clone(), reply.clone()];
        Ok((Attempt { shared, messages }, Bytes(reply)))
    }
}

impl Attempt {
    pub fn accept(
        self,
        own: Fingerprint,
        introduction: &Introduction,
        confirmation: &Bytes,
        welcome: &Welcome,
    ) -> Result<Bytes, PairError> {
        let [first, second] = &self.messages;
        let introduction = json(introduction);
        proof(
            &self.shared,
            "device",
            [first, second],
            &own,
            &[&introduction],
        )
        .verify_slice(&confirmation.0)
        .map_err(|_| PairError::Mismatch)?;
        let parts = [introduction.as_slice(), &json(welcome)];
        let mac = proof(&self.shared, "gateway", [first, second], &own, &parts);
        Ok(Bytes(mac.finalize().into_bytes().to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::DeviceKey;

    const CERT: Fingerprint = [7; 32];

    fn code(text: &str) -> Code {
        text.parse().unwrap()
    }

    fn introduction() -> Introduction {
        let key = DeviceKey::generate().public();
        Introduction {
            id: DeviceId::made_at(1),
            key,
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        }
    }

    fn welcome() -> Welcome {
        let key = DeviceKey::generate().public();
        Welcome {
            gateway: DeviceId::made_at(1),
            key,
            name: "atlas".into(),
            you_are: None,
        }
    }

    #[test]
    fn the_right_code_pairs_both_ways() {
        let mut offer = Offer::new(code("K7Q4M2"), 0);
        let (joining, first) = Joining::start(&code("k7q4m2 "));
        let (attempt, reply) = offer.answer(&first, false, 1).unwrap();
        let (intro, welcome) = (introduction(), welcome());
        let (proving, confirmation) = joining.prove(&reply, CERT, &intro).unwrap();
        let back = attempt
            .accept(CERT, &intro, &confirmation, &welcome)
            .unwrap();
        assert_eq!(proving.check(&welcome, &back), Ok(()));
    }

    #[test]
    fn a_wrong_code_fails() {
        let (joining, first) = Joining::start(&code("AAAAAA"));
        let (attempt, reply) = Offer::new(code("K7Q4M2"), 0)
            .answer(&first, false, 1)
            .unwrap();
        let intro = introduction();
        let (_, confirmation) = joining.prove(&reply, CERT, &intro).unwrap();
        let result = attempt.accept(CERT, &intro, &confirmation, &welcome());
        assert_eq!(result, Err(PairError::Mismatch));
    }

    #[test]
    fn someone_in_between_is_caught_even_passing_every_message_along() {
        let code = code("K7Q4M2");
        let (joining, first) = Joining::start(&code);
        let (attempt, reply) = Offer::new(code, 0).answer(&first, false, 1).unwrap();
        let intro = introduction();
        let (_, confirmation) = joining.prove(&reply, [9; 32], &intro).unwrap();
        let result = attempt.accept(CERT, &intro, &confirmation, &welcome());
        assert_eq!(result, Err(PairError::Mismatch));
    }

    #[test]
    fn nobody_can_swap_in_another_key_on_the_way() {
        let run = |swap_device: bool, swap_gateway: bool| {
            let code = code("K7Q4M2");
            let (joining, first) = Joining::start(&code);
            let (attempt, reply) = Offer::new(code, 0).answer(&first, false, 1).unwrap();
            let (intro, real) = (introduction(), welcome());
            let (proving, confirmation) = joining.prove(&reply, CERT, &intro).unwrap();
            let arrives = if swap_device { introduction() } else { intro };
            let back = attempt.accept(CERT, &arrives, &confirmation, &real)?;
            proving.check(&if swap_gateway { welcome() } else { real }, &back)
        };
        assert_eq!(run(false, false), Ok(()));
        assert_eq!(run(true, false), Err(PairError::Mismatch));
        assert_eq!(run(false, true), Err(PairError::Mismatch));
    }

    #[test]
    fn a_code_runs_out_of_time_and_tries() {
        let (_, first) = Joining::start(&code("AAAAAA"));
        let mut offer = Offer::new(code("K7Q4M2"), 0);
        assert!(
            offer
                .answer(&first, false, CODE_LIFETIME_MS)
                .is_err_and(|e| e == PairError::Expired)
        );
        for _ in 0..MAX_TRIES {
            assert!(offer.answer(&first, false, 1).is_ok());
        }
        assert!(
            offer
                .answer(&first, false, 1)
                .is_err_and(|e| e == PairError::Expired)
        );
        assert!(offer.answer(&Bytes(vec![]), false, 1).is_err());
    }

    #[test]
    fn codes_are_easy_to_type_and_never_printed_by_accident() {
        for _ in 0..200 {
            let code = Code::generate();
            assert_eq!(code.reveal().parse(), Ok(code.clone()));
            assert!(!code.reveal().contains(['0', 'O', '1', 'I', 'L']));
            assert_eq!(format!("{code:?}"), "Code(…)");
        }
        for bad in ["", "K7Q4M", "K7Q4M22", "K7Q4M!", "K7Q4M0"] {
            assert_eq!(bad.parse::<Code>(), Err(PairError::BadCode), "{bad}");
        }
    }
}
