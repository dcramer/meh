use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::STANDARD};

pub const PREFIX: &str = "whsec_";
const VERSION: &str = "v1,";
const LONGEST_ID: usize = 256;
const WINDOW_S: u64 = 5 * 60;

pub struct WebhookSignature<'a> {
    pub id: &'a str,
    timestamp: &'a str,
    signatures: Vec<Vec<u8>>,
}

impl<'a> WebhookSignature<'a> {
    pub fn read(header: impl Fn(&str) -> Option<&'a str>, now_ms: u64) -> Option<Self> {
        let (id, timestamp) = (header("webhook-id")?, header("webhook-timestamp")?);
        let sent_s: u64 = timestamp.parse().ok()?;
        if id.is_empty() || id.len() > LONGEST_ID || sent_s.abs_diff(now_ms / 1000) > WINDOW_S {
            return None;
        }
        let all = header("webhook-signature")?.split(' ');
        let all = all.filter_map(|one| STANDARD.decode(one.strip_prefix(VERSION)?).ok());
        Some(Self {
            id,
            timestamp,
            signatures: all.collect(),
        })
    }

    pub fn is_by(&self, secret: &[u8], body: &[u8]) -> bool {
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
        let mut signed = Vec::with_capacity(body.len() + 128);
        for part in [self.id, ".", self.timestamp, "."] {
            signed.extend_from_slice(part.as_bytes());
        }
        signed.extend_from_slice(body);
        let mut all = self.signatures.iter().take(4);
        all.any(|one| hmac::verify(&key, &signed, one).is_ok())
    }
}

pub fn secret_text(secret: &[u8]) -> String {
    format!("{PREFIX}{}", STANDARD.encode(secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const SECRET: &str = "MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
    const ID: &str = "msg_p5jXN8AQM9LWM0D4loKWxJek";
    const AT_S: u64 = 1_614_265_330;
    const SIGNATURE: &str = "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=";
    const BODY: &[u8] = br#"{"test": 2432232314}"#;

    fn is_signed(signature: &str, now_s: u64, body: &[u8]) -> bool {
        is_signed_as(ID, signature, now_s, body)
    }

    fn is_signed_as(id: &str, signature: &str, now_s: u64, body: &[u8]) -> bool {
        let at = AT_S.to_string();
        let headers = BTreeMap::from([
            ("webhook-id", id),
            ("webhook-timestamp", at.as_str()),
            ("webhook-signature", signature),
        ]);
        let read = WebhookSignature::read(|name| headers.get(name).copied(), now_s * 1000);
        let secret = STANDARD.decode(SECRET).unwrap();
        read.is_some_and(|its| its.is_by(&secret, body))
    }

    #[test]
    fn an_id_has_a_longest_length() {
        let secret = STANDARD.decode(SECRET).unwrap();
        let is_taken = |id: &str| {
            let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
            let signature = hmac::sign(&key, format!("{id}.{AT_S}.{{}}").as_bytes());
            let signature = format!("v1,{}", STANDARD.encode(signature));
            is_signed_as(id, &signature, AT_S, b"{}")
        };
        assert!(is_taken(&"a".repeat(LONGEST_ID)));
        assert!(!is_taken(&"a".repeat(LONGEST_ID + 1)));
    }

    #[test]
    fn only_what_was_signed_within_five_minutes_is_taken() {
        assert!(is_signed(SIGNATURE, AT_S, BODY));
        assert!(is_signed(SIGNATURE, AT_S + WINDOW_S, BODY));
        assert!(is_signed(SIGNATURE, AT_S - WINDOW_S, BODY));
        assert!(!is_signed(SIGNATURE, AT_S + WINDOW_S + 1, BODY));
        assert!(!is_signed(SIGNATURE, AT_S - WINDOW_S - 1, BODY));
        assert!(!is_signed(SIGNATURE, AT_S, b"{}"));
        let rotated = format!("v1a,AAAA v1,AAAA {SIGNATURE}");
        assert!(is_signed(&rotated, AT_S, BODY));
        for wrong in ["", "v1,", "v1,%", &SIGNATURE[3..]] {
            assert!(!is_signed(wrong, AT_S, BODY), "{wrong}");
        }
    }
}
