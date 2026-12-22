use crate::keys::{DeviceKey, PublicKey, Purpose};
use aws_lc_rs::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    agreement::{self, EphemeralPrivateKey, PrivateKey, UnparsedPublicKey, X25519},
    rand::SystemRandom,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

const VERSION: u8 = 1;
const INFO: &[u8] = b"meh-push-v1";
const PADDED_LEN: usize = 2048;
const SIG_LEN: usize = 64;
const MAX_PLAIN_LEN: usize = PADDED_LEN - 2 - SIG_LEN;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const SEALED_LEN: usize = 1 + KEY_LEN + PADDED_LEN + TAG_LEN;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PushCryptoError {
    #[error("alert payload is too large for push")]
    TooLarge,
    #[error("push payload couldn't be opened")]
    Invalid,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PushPublicKey([u8; KEY_LEN]);

impl PushPublicKey {
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl std::fmt::Display for PushPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl std::fmt::Debug for PushPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PushPublicKey({self})")
    }
}

impl Serialize for PushPublicKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PushPublicKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bytes = URL_SAFE_NO_PAD
            .decode(String::deserialize(d)?)
            .map_err(serde::de::Error::custom)?;
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| serde::de::Error::custom("a push key is 32 bytes"))
    }
}

pub struct PushKeyPair {
    secret: [u8; KEY_LEN],
    public: PushPublicKey,
}

impl PushKeyPair {
    pub fn generate() -> Self {
        Self::from_secret(rand::random())
    }

    pub fn from_secret(secret: [u8; KEY_LEN]) -> Self {
        let key = PrivateKey::from_private_key(&X25519, &secret).expect("32-byte X25519 secret");
        let public_bytes: [u8; KEY_LEN] = key
            .compute_public_key()
            .expect("X25519 public key")
            .as_ref()
            .try_into()
            .expect("32-byte X25519 public key");
        Self {
            secret,
            public: PushPublicKey(public_bytes),
        }
    }

    pub fn public(&self) -> PushPublicKey {
        self.public
    }

    pub fn secret_bytes(&self) -> &[u8; KEY_LEN] {
        &self.secret
    }

    pub fn open(&self, gateway: PublicKey, sealed_b64u: &str) -> Result<Vec<u8>, PushCryptoError> {
        let raw = URL_SAFE_NO_PAD
            .decode(sealed_b64u)
            .map_err(|_| PushCryptoError::Invalid)?;
        if raw.len() != SEALED_LEN || raw[0] != VERSION {
            return Err(PushCryptoError::Invalid);
        }
        let eph_pub: [u8; KEY_LEN] = raw[1..1 + KEY_LEN]
            .try_into()
            .map_err(|_| PushCryptoError::Invalid)?;
        let private = PrivateKey::from_private_key(&X25519, &self.secret)
            .map_err(|_| PushCryptoError::Invalid)?;
        let peer = UnparsedPublicKey::new(&X25519, eph_pub);
        let gateway_bytes = gateway.as_bytes();
        let (key_bytes, nonce_bytes) =
            agreement::agree(&private, peer, PushCryptoError::Invalid, |shared| {
                Ok(derive(shared, &eph_pub, &self.public.0, gateway_bytes))
            })?;
        let key = LessSafeKey::new(
            UnboundKey::new(&CHACHA20_POLY1305, &key_bytes)
                .map_err(|_| PushCryptoError::Invalid)?,
        );
        let aad = aad(&eph_pub, &self.public.0, gateway_bytes);
        let mut buf = raw[1 + KEY_LEN..].to_vec();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(aad),
                &mut buf,
            )
            .map_err(|_| PushCryptoError::Invalid)?;
        if plain.len() != PADDED_LEN {
            return Err(PushCryptoError::Invalid);
        }
        let len = u16::from_be_bytes([plain[0], plain[1]]) as usize;
        if len > MAX_PLAIN_LEN {
            return Err(PushCryptoError::Invalid);
        }
        let body = &plain[2..2 + len];
        let sig = &plain[2 + len..2 + len + SIG_LEN];
        let signed = alert_signed_bytes(&eph_pub, &self.public.0, body);
        gateway
            .verify(Purpose::PushAlert, &signed, sig)
            .map_err(|_| PushCryptoError::Invalid)?;
        Ok(body.to_vec())
    }
}

pub fn seal(
    gateway: &DeviceKey,
    recipient: PushPublicKey,
    plaintext: &[u8],
) -> Result<String, PushCryptoError> {
    if plaintext.len() > MAX_PLAIN_LEN {
        return Err(PushCryptoError::TooLarge);
    }
    let rng = SystemRandom::new();
    let eph = EphemeralPrivateKey::generate(&X25519, &rng).map_err(|_| PushCryptoError::Invalid)?;
    let eph_pub: [u8; KEY_LEN] = eph
        .compute_public_key()
        .map_err(|_| PushCryptoError::Invalid)?
        .as_ref()
        .try_into()
        .map_err(|_| PushCryptoError::Invalid)?;
    let peer = UnparsedPublicKey::new(&X25519, recipient.0);
    let gateway_pub = gateway.public();
    let gateway_bytes = gateway_pub.as_bytes();
    let (key_bytes, nonce_bytes) =
        agreement::agree_ephemeral(eph, peer, PushCryptoError::Invalid, |shared| {
            Ok(derive(shared, &eph_pub, &recipient.0, gateway_bytes))
        })?;
    let signed = alert_signed_bytes(&eph_pub, &recipient.0, plaintext);
    let sig = gateway.sign(Purpose::PushAlert, &signed);
    let mut padded = vec![0u8; PADDED_LEN];
    padded[..2].copy_from_slice(&(plaintext.len() as u16).to_be_bytes());
    padded[2..2 + plaintext.len()].copy_from_slice(plaintext);
    padded[2 + plaintext.len()..2 + plaintext.len() + SIG_LEN].copy_from_slice(&sig);
    let key = LessSafeKey::new(
        UnboundKey::new(&CHACHA20_POLY1305, &key_bytes).map_err(|_| PushCryptoError::Invalid)?,
    );
    let aad = aad(&eph_pub, &recipient.0, gateway_bytes);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(aad),
        &mut padded,
    )
    .map_err(|_| PushCryptoError::Invalid)?;
    let mut out = Vec::with_capacity(SEALED_LEN);
    out.push(VERSION);
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&padded);
    Ok(URL_SAFE_NO_PAD.encode(out))
}

pub fn canonical_push_body(
    sent: i64,
    token: &str,
    thread: &str,
    until: u64,
    silent: bool,
    sealed: &str,
) -> String {
    let silent = if silent { "1" } else { "0" };
    format!("{sent}\n{token}\n{thread}\n{until}\n{silent}\n{sealed}")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushAlert {
    pub thread: String,
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default)]
    pub badge: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<String>,
}

impl PushAlert {
    pub fn fit(mut self) -> Vec<u8> {
        self.choices.truncate(3);
        let bytes = serde_json::to_vec(&self).expect("PushAlert serializes");
        if bytes.len() <= MAX_PLAIN_LEN {
            return bytes;
        }
        let excess = bytes.len() - MAX_PLAIN_LEN + 16;
        let keep = self.text.len().saturating_sub(excess);
        let cut = self.text.floor_char_boundary(keep);
        self.text.truncate(cut);
        self.text.push('…');
        let bytes = serde_json::to_vec(&self).expect("PushAlert serializes");
        if bytes.len() <= MAX_PLAIN_LEN {
            return bytes;
        }
        self.choices.clear();
        self.text.clear();
        serde_json::to_vec(&self).expect("PushAlert serializes")
    }
}

pub fn seal_alert(
    gateway: &DeviceKey,
    recipient: PushPublicKey,
    alert: PushAlert,
) -> Result<String, PushCryptoError> {
    seal(gateway, recipient, &alert.fit())
}

fn alert_signed_bytes(
    eph_pub: &[u8; KEY_LEN],
    phone_pub: &[u8; KEY_LEN],
    plaintext: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(KEY_LEN * 2 + plaintext.len());
    out.extend_from_slice(eph_pub);
    out.extend_from_slice(phone_pub);
    out.extend_from_slice(plaintext);
    out
}

fn derive(
    shared: &[u8],
    eph_pub: &[u8; KEY_LEN],
    phone_pub: &[u8; KEY_LEN],
    gateway_pub: &[u8; KEY_LEN],
) -> ([u8; KEY_LEN], [u8; NONCE_LEN]) {
    let mut salt = [0u8; KEY_LEN * 3];
    salt[..KEY_LEN].copy_from_slice(eph_pub);
    salt[KEY_LEN..KEY_LEN * 2].copy_from_slice(phone_pub);
    salt[KEY_LEN * 2..].copy_from_slice(gateway_pub);
    let hkdf = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut okm = [0u8; KEY_LEN + NONCE_LEN];
    hkdf.expand(INFO, &mut okm).expect("44-byte HKDF output");
    let mut key = [0u8; KEY_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    key.copy_from_slice(&okm[..KEY_LEN]);
    nonce.copy_from_slice(&okm[KEY_LEN..]);
    (key, nonce)
}

fn aad(eph_pub: &[u8; KEY_LEN], phone_pub: &[u8; KEY_LEN], gateway_pub: &[u8; KEY_LEN]) -> Vec<u8> {
    let mut out = Vec::with_capacity(INFO.len() + 1 + KEY_LEN * 3);
    out.extend_from_slice(INFO);
    out.push(VERSION);
    out.extend_from_slice(eph_pub);
    out.extend_from_slice(phone_pub);
    out.extend_from_slice(gateway_pub);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_payloads_have_fixed_size_and_round_trip() {
        let gateway = DeviceKey::generate();
        let phone = PushKeyPair::generate();
        let short = seal(&gateway, phone.public(), br#"{"title":"hi"}"#).unwrap();
        let long_msg = "x".repeat(1500);
        let long = seal(&gateway, phone.public(), long_msg.as_bytes()).unwrap();
        assert_eq!(short.len(), long.len());
        assert!(short.len() < 2850);
        assert_eq!(
            phone.open(gateway.public(), &short).unwrap(),
            br#"{"title":"hi"}"#
        );
        assert_eq!(
            phone.open(gateway.public(), &long).unwrap(),
            long_msg.as_bytes()
        );
    }

    #[test]
    fn another_phone_another_gateway_or_tampered_bytes_cannot_open_a_sealed_payload() {
        let gateway = DeviceKey::generate();
        let other_gateway = DeviceKey::generate();
        let phone = PushKeyPair::generate();
        let other_phone = PushKeyPair::generate();
        let sealed = seal(&gateway, phone.public(), b"secret alert").unwrap();
        assert_eq!(
            other_phone.open(gateway.public(), &sealed),
            Err(PushCryptoError::Invalid)
        );
        assert_eq!(
            phone.open(other_gateway.public(), &sealed),
            Err(PushCryptoError::Invalid)
        );

        let mut bytes = URL_SAFE_NO_PAD.decode(&sealed).unwrap();
        bytes[100] ^= 0x01;
        let tampered = URL_SAFE_NO_PAD.encode(bytes);
        assert_eq!(
            phone.open(gateway.public(), &tampered),
            Err(PushCryptoError::Invalid)
        );
    }

    #[test]
    fn oversized_plaintext_is_refused() {
        let gateway = DeviceKey::generate();
        let phone = PushKeyPair::generate();
        assert_eq!(
            seal(&gateway, phone.public(), &vec![b'a'; MAX_PLAIN_LEN + 1]),
            Err(PushCryptoError::TooLarge)
        );
    }
}
