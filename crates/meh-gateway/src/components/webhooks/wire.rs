use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const CONNECT: &str = "/v1/connect";
pub const ANSWERS: &str = "/v1/answers/";
const LONGEST_ID: usize = 128;

#[derive(Serialize)]
pub struct Connect {
    pub keys: Vec<String>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Ready {
        urls: Vec<String>,
    },
    Delivery(Delivery),
    Ping,
    Reconnect,
    Replaced,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, PartialEq, Deserialize)]
pub struct Delivery {
    pub id: String,
    pub address: String,
    pub method: String,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default, deserialize_with = "from_base64")]
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    #[serde(serialize_with = "as_base64")]
    pub body: Vec<u8>,
}

fn from_base64<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(from)?;
    STANDARD.decode(text).map_err(serde::de::Error::custom)
}

fn as_base64<S: serde::Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&STANDARD.encode(bytes))
}

impl fmt::Debug for Delivery {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "a webhook of {} bytes", self.body.len())
    }
}

impl Delivery {
    pub fn has_valid_id(&self) -> bool {
        let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
        (1..=LONGEST_ID).contains(&self.id.len()) && self.id.bytes().all(is_allowed)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let mut all = self.headers.iter();
        let found = all.find(|(its, _)| its.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }
}

impl Answer {
    pub fn status(status: u16) -> Self {
        Self {
            status,
            headers: vec![],
            body: vec![],
        }
    }

    pub fn json(status: u16, body: &impl Serialize) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_vec(body).expect("it's only text and JSON"),
        }
    }

    pub fn retry_in(seconds: u32) -> Self {
        Self {
            headers: vec![("retry-after".to_owned(), seconds.to_string())],
            ..Self::status(503)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::webhooks::address_of;
    use serde_json::{Value, json};

    const WIRE: &str = include_str!("../../../../../meh-webhook-relay/wire.json");

    #[test]
    fn the_gateway_and_the_relay_say_the_same() {
        let wire: Value = serde_json::from_str(WIRE).unwrap();
        let reads =
            |name: &str| -> StreamEvent { serde_json::from_value(wire[name].clone()).unwrap() };
        assert_eq!(wire["paths"]["connect"], CONNECT);
        assert_eq!(wire["paths"]["answer"], format!("{ANSWERS}{{id}}"));
        let key = wire["connect"]["keys"][0].as_str().unwrap();
        let asked = Connect {
            keys: vec![key.to_owned()],
        };
        assert_eq!(serde_json::to_value(asked).unwrap(), wire["connect"]);
        let address = address_of(key);
        let StreamEvent::Ready { urls } = reads("ready") else {
            panic!("it isn't ready")
        };
        assert!(urls[0].ends_with(&address), "{urls:?}");
        let StreamEvent::Delivery(delivery) = reads("delivery") else {
            panic!("it isn't a delivery")
        };
        assert!(delivery.has_valid_id());
        assert_eq!(delivery.address, address);
        for id in ["", "../connect", &"a".repeat(129)] {
            let id = id.to_owned();
            assert!(
                !Delivery {
                    id,
                    ..delivery.clone()
                }
                .has_valid_id()
            );
        }
        assert_eq!(
            delivery.body,
            wire["webhook"]["body"].as_str().unwrap().as_bytes()
        );
        assert_eq!(delivery.header("X-Signature-256"), Some("sha256=0123"));
        assert_eq!(reads("ping"), StreamEvent::Ping);
        assert_eq!(reads("reconnect"), StreamEvent::Reconnect);
        assert_eq!(reads("replaced"), StreamEvent::Replaced);
        let later = json!({"type": "later", "urls": 1});
        assert_eq!(
            serde_json::from_value::<StreamEvent>(later).unwrap(),
            StreamEvent::Unknown
        );
        let mut answer = Answer::json(200, &json!({"ok": true}));
        answer
            .headers
            .push(("x-hook-secret".to_owned(), "0123".to_owned()));
        assert_eq!(serde_json::to_value(answer).unwrap(), wire["answer"]);
    }
}
