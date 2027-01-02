use crate::api::gateway_migration::BlockingThread;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RpcErrorKind {
    NoThread,
    Gone,
    Unreachable,
    TimedOut,
    TooOld,
    NotARepository,
    NoModel,
    Archived,
    Asked,
    MovedOn,
    NoMessage,
    Taken,
    NotYet,
    NoPreview,
    Expired,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub kind: RpcErrorKind,
    pub words: String,
    pub blocked_by: Vec<BlockingThread>,
}

impl RpcError {
    pub fn new(kind: RpcErrorKind, words: impl Into<String>) -> Self {
        let words = words.into();
        Self {
            kind,
            words,
            blocked_by: vec![],
        }
    }

    pub fn with_blocked_by(mut self, blocked_by: Vec<BlockingThread>) -> Self {
        self.blocked_by = blocked_by;
        self
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for RpcError {}

impl From<String> for RpcError {
    fn from(words: String) -> Self {
        Self::new(RpcErrorKind::Other, words)
    }
}

impl From<&str> for RpcError {
    fn from(words: &str) -> Self {
        words.to_owned().into()
    }
}

pub type RpcResult = Result<Value, RpcError>;

pub trait RpcRequest {
    type Reply: Serialize + DeserializeOwned;
}

pub async fn answer<R, F, E>(request: R, by: impl FnOnce(R) -> F) -> RpcResult
where
    R: RpcRequest,
    F: Future<Output = Result<R::Reply, E>>,
    E: Into<RpcError>,
{
    written::<R>(by(request).await.map_err(Into::into)?)
}

pub fn answer_now<R, E>(request: R, by: impl FnOnce(R) -> Result<R::Reply, E>) -> RpcResult
where
    R: RpcRequest,
    E: Into<RpcError>,
{
    written::<R>(by(request).map_err(Into::into)?)
}

pub fn written<R: RpcRequest>(reply: R::Reply) -> RpcResult {
    serde_json::to_value(reply).map_err(|error| error.to_string().into())
}

pub fn fine<T>(reply: T) -> Result<T, RpcError> {
    Ok(reply)
}

pub fn read<R: RpcRequest>(answer: Value) -> Result<R::Reply, RpcError> {
    serde_json::from_value(answer)
        .map_err(|error| format!("that device returned an unexpected response: {error}").into())
}

pub mod sent {
    use super::{RpcError, RpcErrorKind, RpcResult};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    use super::BlockingThread;

    #[derive(Serialize, Deserialize)]
    struct Sent<R> {
        result: R,
        #[serde(default, skip_serializing_if = "is_other")]
        kind: RpcErrorKind,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        blocked_by: Vec<BlockingThread>,
    }

    fn is_other(kind: &RpcErrorKind) -> bool {
        *kind == RpcErrorKind::Other
    }

    pub fn serialize<S: Serializer>(answer: &RpcResult, to: S) -> Result<S::Ok, S::Error> {
        let kind = answer.as_ref().err().map(|failure| failure.kind);
        let kind = kind.unwrap_or_default();
        let result = answer.as_ref().map_err(|failure| failure.words.as_str());
        let blocked_by = answer
            .as_ref()
            .err()
            .map(|failure| failure.blocked_by.clone())
            .unwrap_or_default();
        Sent {
            result,
            kind,
            blocked_by,
        }
        .serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<RpcResult, D::Error> {
        let Sent {
            result,
            kind,
            blocked_by,
        } = Sent::<Result<Value, String>>::deserialize(from)?;
        Ok(result.map_err(|words| RpcError {
            kind,
            words,
            blocked_by,
        }))
    }
}

macro_rules! requests {
    (
        $(#[$about:meta])*
        pub enum $all:ident {
            $(
                $(#[$how:meta])*
                $one:ident $({ $($(#[$is:meta])* $field:ident: $type:ty),* $(,)? })? $(=> $reply:ty)?;
            )+
        }
    ) => {
        #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, strum::IntoStaticStr)]
        $(#[$about])*
        #[strum(serialize_all = "snake_case")]
        pub enum $all {
            $($(#[$how])* $one($one),)+
        }

        $(
            $(
                #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
                pub struct $one {
                    $($(#[$is])* pub $field: $type,)*
                }
            )?

            $(impl $crate::rpc::RpcRequest for $one {
                type Reply = $reply;
            })?

            impl From<$one> for $all {
                fn from(one: $one) -> Self {
                    Self::$one(one)
                }
            }
        )+
    };
}
pub(crate) use requests;
