use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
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
pub struct Failure {
    pub kind: FailureKind,
    pub words: String,
}

impl Failure {
    pub fn new(kind: FailureKind, words: impl Into<String>) -> Self {
        let words = words.into();
        Self { kind, words }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for Failure {}

impl From<String> for Failure {
    fn from(words: String) -> Self {
        Self::new(FailureKind::Other, words)
    }
}

impl From<&str> for Failure {
    fn from(words: &str) -> Self {
        words.to_owned().into()
    }
}

pub type Answer = Result<Value, Failure>;

pub trait Request {
    type Reply: Serialize + DeserializeOwned;
}

pub async fn answer<R, F, E>(request: R, by: impl FnOnce(R) -> F) -> Answer
where
    R: Request,
    F: Future<Output = Result<R::Reply, E>>,
    E: Into<Failure>,
{
    written::<R>(by(request).await.map_err(Into::into)?)
}

pub fn answer_now<R, E>(request: R, by: impl FnOnce(R) -> Result<R::Reply, E>) -> Answer
where
    R: Request,
    E: Into<Failure>,
{
    written::<R>(by(request).map_err(Into::into)?)
}

pub fn written<R: Request>(reply: R::Reply) -> Answer {
    serde_json::to_value(reply).map_err(|error| error.to_string().into())
}

pub fn fine<T>(reply: T) -> Result<T, Failure> {
    Ok(reply)
}

pub fn read<R: Request>(answer: Value) -> Result<R::Reply, Failure> {
    serde_json::from_value(answer)
        .map_err(|error| format!("that device answered something else: {error}").into())
}

pub mod sent {
    use super::{Answer, Failure, FailureKind};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    #[derive(Serialize, Deserialize)]
    struct Sent<R> {
        result: R,
        #[serde(default, skip_serializing_if = "is_other")]
        kind: FailureKind,
    }

    fn is_other(kind: &FailureKind) -> bool {
        *kind == FailureKind::Other
    }

    pub fn serialize<S: Serializer>(answer: &Answer, to: S) -> Result<S::Ok, S::Error> {
        let kind = answer.as_ref().err().map(|failure| failure.kind);
        let kind = kind.unwrap_or_default();
        let result = answer.as_ref().map_err(|failure| failure.words.as_str());
        Sent { result, kind }.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Answer, D::Error> {
        let Sent { result, kind } = Sent::<Result<Value, String>>::deserialize(from)?;
        Ok(result.map_err(|words| Failure { kind, words }))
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

            $(impl $crate::answer::Request for $one {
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
