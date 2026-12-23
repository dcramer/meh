use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fmt::Display;

pub struct Signer(EcdsaKeyPair);

impl Signer {
    #[expect(clippy::new_without_default, reason = "it makes a key")]
    pub fn new() -> Self {
        let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
        let pair = EcdsaKeyPair::generate_pkcs8(kind, &SystemRandom::new()).unwrap();
        Self(EcdsaKeyPair::from_pkcs8(kind, pair.as_ref()).unwrap())
    }

    pub fn public(&self) -> String {
        STANDARD.encode(self.0.public_key().as_ref())
    }

    pub fn sign(&self, what: impl AsRef<[u8]>) -> Vec<u8> {
        let signature = self.0.sign(&SystemRandom::new(), what.as_ref());
        signature.unwrap().as_ref().to_vec()
    }

    pub fn seals(&self, said: &str) -> String {
        format!("{said}signed {}\n", STANDARD.encode(self.sign(said)))
    }

    pub fn notice(&self, at: u64, version: impl Display, build: u32) -> String {
        self.seals(&format!(
            "meh notice {at}\nversion {version}\nbuild {build}\n"
        ))
    }
}
