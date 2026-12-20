use super::Moved;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, strum::VariantArray)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unreadable,
    TooLarge,
    UnknownRequest,
    TooOld,
    SignedOut,
    NotPaired,
    Suspended,
    BadSignature,
    BadCode,
    WrongCode,
    CodeOver,
    AlreadySetUp,
    ChangeRefused,
    NoThread,
    Gone,
    NotARepository,
    NoModel,
    Archived,
    Asked,
    MovedOn,
    NoMessage,
    Taken,
    Refused,
    DeviceTooOld,
    Offline,
    TooSlow,
    Moving,
    Moved,
    Failed,
}

impl ErrorCode {
    pub const ALL: &[Self] = <Self as strum::VariantArray>::VARIANTS;

    pub fn status(self) -> u16 {
        match self {
            Self::Unreadable | Self::BadCode | Self::ChangeRefused => 400,
            Self::SignedOut => 401,
            Self::NotPaired | Self::BadSignature | Self::WrongCode => 403,
            Self::UnknownRequest | Self::NoThread => 404,
            Self::AlreadySetUp
            | Self::NotARepository
            | Self::NoModel
            | Self::Archived
            | Self::Asked
            | Self::MovedOn
            | Self::NoMessage
            | Self::Taken
            | Self::Refused
            | Self::DeviceTooOld => 409,
            Self::CodeOver | Self::Gone => 410,
            Self::TooLarge => 413,
            Self::Moved => 421,
            Self::Suspended => 423,
            Self::TooOld => 426,
            Self::Failed => 500,
            Self::Offline | Self::Moving => 503,
            Self::TooSlow => 504,
        }
    }

    pub fn guessed(status: u16, route: &str) -> Self {
        let is_pairing = route.starts_with("/v1/pair/");
        match status {
            401 => Self::SignedOut,
            403 if is_pairing => Self::WrongCode,
            403 => Self::NotPaired,
            404 if route.starts_with("/v1/threads/") => Self::NoThread,
            404 | 405 => Self::UnknownRequest,
            410 => Self::CodeOver,
            413 => Self::TooLarge,
            421 => Self::Moved,
            422 => Self::Unreadable,
            423 => Self::Suspended,
            426 => Self::TooOld,
            502 | 503 => Self::Offline,
            504 => Self::TooSlow,
            500.. => Self::Failed,
            _ => Self::Refused,
        }
    }

    pub fn is_certain(self) -> bool {
        self.status() < 500
    }

    pub fn needs_a_newer_gateway(self) -> bool {
        matches!(self, Self::UnknownRequest | Self::Unreadable)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    #[serde(alias = "detail")]
    pub error: String,
    #[serde(
        default,
        deserialize_with = "if_known",
        skip_serializing_if = "Option::is_none"
    )]
    pub code: Option<ErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Box<Moved>>,
}

pub const PROBLEM: &str = "application/problem+json";

#[derive(Serialize)]
pub struct Detailed<'a> {
    pub r#type: &'static str,
    pub title: &'a str,
    pub status: u16,
    pub detail: &'a str,
    pub code: ErrorCode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved: Option<&'a Moved>,
}

fn if_known<'de, D: Deserializer<'de>>(from: D) -> Result<Option<ErrorCode>, D::Error> {
    let code = Value::deserialize(from)?;
    Ok(serde_json::from_value(code).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_code_from_a_newer_gateway_or_none_from_an_older_one_can_be_read() {
        let read = |body: Value| serde_json::from_value::<Problem>(body).unwrap();
        assert_eq!(read(json!({"error": "no"})).code, None);
        assert_eq!(read(json!({"error": "no", "code": "on_fire"})).code, None);
        assert_eq!(read(json!({"error": "no", "code": {"a": 1}})).code, None);
        let known = read(json!({"error": "no", "code": "no_thread"}));
        assert_eq!(known.code, Some(ErrorCode::NoThread));
    }

    #[test]
    fn both_forms_of_a_problem_can_be_read() {
        let detailed = Detailed {
            r#type: "about:blank",
            title: "Conflict",
            status: 409,
            detail: "it's archived",
            code: ErrorCode::Refused,
            moved: None,
        };
        let read: Problem = serde_json::from_value(json!(detailed)).unwrap();
        assert_eq!(read.error, "it's archived");
        assert_eq!(read.code, Some(ErrorCode::Refused));
    }

    #[test]
    fn an_older_gateways_status_is_the_best_guess_there_is() {
        let guess = ErrorCode::guessed;
        assert_eq!(guess(404, "/v1/threads/{thread}/log"), ErrorCode::NoThread);
        assert_eq!(guess(404, "/v1/projects"), ErrorCode::UnknownRequest);
        assert_eq!(guess(403, "/v1/index"), ErrorCode::NotPaired);
        assert_eq!(guess(423, "/v1/index"), ErrorCode::Suspended);
        assert_eq!(guess(403, "/v1/pair/finish"), ErrorCode::WrongCode);
        assert_eq!(guess(418, "/v1/index"), ErrorCode::Refused);
        for status in 400..600 {
            let code = guess(status, "/v1/index");
            assert_eq!(code.is_certain(), status < 500, "{status}");
        }
    }
}
