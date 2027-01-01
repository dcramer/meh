use super::Moved;
use super::gateway_migration::BlockingThread;
use meh_proto::compat_serde::if_known;
use serde::{Deserialize, Serialize};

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
    BadCode,
    WrongCode,
    CodeOver,
    AlreadySetUp,
    NoThread,
    Gone,
    NotARepository,
    NoModel,
    Archived,
    Asked,
    MovedOn,
    NoMessage,
    Taken,
    NoPreview,
    Refused,
    DeviceTooOld,
    Offline,
    TooSlow,
    Busy,
    Moving,
    Moved,
    Failed,
}

impl ErrorCode {
    pub const ALL: &[Self] = <Self as strum::VariantArray>::VARIANTS;

    pub fn status(self) -> u16 {
        match self {
            Self::Unreadable | Self::BadCode => 400,
            Self::SignedOut => 401,
            Self::NotPaired | Self::WrongCode => 403,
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
            Self::NoPreview => 422,
            Self::Moved => 421,
            Self::Suspended => 423,
            Self::TooOld => 426,
            Self::Busy => 429,
            Self::Failed => 500,
            Self::Offline | Self::Moving => 503,
            Self::TooSlow => 504,
        }
    }

    pub fn of_status(status: u16) -> Self {
        match status {
            401 => Self::SignedOut,
            403 => Self::NotPaired,
            404 | 405 => Self::UnknownRequest,
            423 => Self::Suspended,
            426 => Self::TooOld,
            429 => Self::Busy,
            500.. => Self::Failed,
            _ => Self::Refused,
        }
    }

    pub fn is_certain(self) -> bool {
        self.status() < 500 && self != Self::Busy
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<BlockingThread>,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<BlockingThread>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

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
            blocked_by: vec![],
        };
        let read: Problem = serde_json::from_value(json!(detailed)).unwrap();
        assert_eq!(read.error, "it's archived");
        assert_eq!(read.code, Some(ErrorCode::Refused));
    }

    #[test]
    fn blocked_threads_from_a_newer_gateway_are_read_and_older_ones_have_none() {
        let thread = meh_proto::id::ThreadId::made_at(1);
        let device = meh_proto::id::DeviceId::made_at(2);
        let body = json!({
            "error": "atlas is running a thread",
            "code": "refused",
            "blocked_by": [{
                "thread": thread,
                "title": "Fix it",
                "device": device,
                "device_name": "atlas"
            }]
        });
        let read = serde_json::from_value::<Problem>(body).unwrap();
        assert_eq!(read.blocked_by.len(), 1);
        assert_eq!(read.blocked_by[0].thread, thread);
        assert_eq!(read.blocked_by[0].device_name, "atlas");
        let old = serde_json::from_value::<Problem>(json!({"error": "no"})).unwrap();
        assert!(old.blocked_by.is_empty());
    }
}
