use crate::api::ErrorCode;
use percent_encoding::percent_decode_str;
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub(super) struct Known {
    pub path: String,
    pub body: Option<Vec<u8>>,
}

pub(super) fn knows(path: &str, body: Option<&[u8]>) -> Option<Known> {
    let parts: Vec<_> = path.split('/').skip(1).collect();
    let body = body.map(<[u8]>::to_vec);
    let (path, body) = match parts[..] {
        ["v2", "challenges"] => ("/v1/challenge".into(), Some(b"null".to_vec())),
        ["v2", "tokens"] => ("/v1/token".into(), body),
        ["v2", "pairings"] => ("/v1/pair/start".into(), body),
        ["v2", "pairings", pairing, "finish"] => {
            let mut asked: Value = serde_json::from_slice(&body?).ok()?;
            let pairing = percent_decode_str(pairing).decode_utf8().ok()?;
            asked["attempt"] = pairing.into();
            ("/v1/pair/finish".into(), serde_json::to_vec(&asked).ok())
        }
        ["v2", "index"] => ("/v1/index".into(), None),
        ["v2", "builds"] => ("/v1/builds".into(), body),
        ["v2", "builds", sum] => (format!("/v1/builds/{sum}"), body),
        ["v2", "updates"] => ("/v1/updates".into(), body),
        ["v2", "gateway", "settle"] => ("/v1/gateway/settle".into(), body),
        _ => return None,
    };
    Some(Known { path, body })
}

pub(super) fn code_for(status: u16) -> ErrorCode {
    match status {
        401 => ErrorCode::SignedOut,
        403 => ErrorCode::NotPaired,
        404 | 405 => ErrorCode::UnknownRequest,
        423 => ErrorCode::Suspended,
        426 => ErrorCode::TooOld,
        500.. => ErrorCode::Failed,
        _ => ErrorCode::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{
            endpoint::{self, Written},
            members::{FinishPairing, MakeChallenge},
            moving::SettleMove,
            updates::{GiveBuildPart, LookForRelease},
        },
        keys::DeviceKey,
        pairing::{Bytes, DeviceKind, Introduction},
    };
    use meh_proto::id::DeviceId;
    use serde_json::json;

    fn known(Written { path, body }: Written) -> Option<(String, Value)> {
        let Known { path, body } = knows(&path, body.as_deref())?;
        let body = body.map_or(Value::Null, |body| serde_json::from_slice(&body).unwrap());
        Some((path, body))
    }

    #[test]
    fn an_older_gateway_is_asked_only_what_brings_it_up() {
        let part = GiveBuildPart {
            sum: "5a".into(),
            at: 3,
            bytes: Bytes(b"hi".to_vec()),
            packed: true,
        };
        let body = json!({"at": 3, "bytes": "aGk=", "packed": true});
        let asked = known(endpoint::write(&part).unwrap());
        assert_eq!(asked, Some(("/v1/builds/5a".into(), body)));
        let asked = known(endpoint::write(&MakeChallenge {}).unwrap());
        assert_eq!(asked, Some(("/v1/challenge".into(), Value::Null)));
        let other = LookForRelease {};
        assert_eq!(known(endpoint::write(&other).unwrap()), None);
    }

    #[test]
    fn it_hears_that_a_move_was_called_off() {
        let settle = SettleMove { stays: false };
        let asked = known(endpoint::write(&settle).unwrap());
        let body = json!({"stays": false});
        assert_eq!(asked, Some(("/v1/gateway/settle".into(), body)));
    }

    #[test]
    fn it_reads_which_pairing_is_finished_in_the_body() {
        let finish = FinishPairing {
            pairing: "p-1_".into(),
            introduction: Introduction {
                id: DeviceId::made_at(1),
                key: DeviceKey::generate().public(),
                name: "desktop".into(),
                kind: DeviceKind::App,
            },
            confirmation: Bytes(vec![1]),
            machine: Some("m".into()),
        };
        let (path, body) = known(endpoint::write(&finish).unwrap()).unwrap();
        assert_eq!(path, "/v1/pair/finish");
        assert_eq!(
            (&body["attempt"], &body["machine"]),
            (&json!("p-1_"), &json!("m"))
        );
    }
}
