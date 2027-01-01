use std::{fmt, str::FromStr};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LEN: usize = 26;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not a valid ID")]
pub struct InvalidId;

fn encode(mut value: u128) -> String {
    let mut out = [0u8; LEN];
    for slot in out.iter_mut().rev() {
        *slot = ALPHABET[(value & 31) as usize];
        value >>= 5;
    }
    String::from_utf8(out.to_vec()).expect("the alphabet is ASCII")
}

fn decode(text: &str) -> Result<u128, InvalidId> {
    if text.len() != LEN || text.as_bytes()[0] > b'7' {
        return Err(InvalidId);
    }
    text.bytes().try_fold(0u128, |acc, byte| {
        let digit = ALPHABET.iter().position(|c| *c == byte).ok_or(InvalidId)?;
        Ok(acc << 5 | digit as u128)
    })
}

fn generate(now_ms: u64) -> u128 {
    (now_ms as u128 & 0xFFFF_FFFF_FFFF) << 80 | rand::random::<u128>() >> 48
}

pub const THREAD_LINK: &str = "meh://thread/";

macro_rules! ids {
    ($($name:ident),+ $(,)?) => {$(
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Id", type = "string"))]
        pub struct $name(u128);

        impl $name {
            pub fn made_at(now_ms: u64) -> Self {
                Self(generate(now_ms))
            }

            pub fn created_ms(self) -> u64 {
                (self.0 >> 80) as u64
            }

            pub fn as_u128(self) -> u128 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&encode(self.0))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), encode(self.0))
            }
        }

        impl FromStr for $name {
            type Err = InvalidId;
            fn from_str(text: &str) -> Result<Self, InvalidId> {
                decode(text).map(Self)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }

        #[cfg(feature = "schema")]
        impl schemars::JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                String::json_schema(generator)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = String::deserialize(d)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    )+};
}

ids! {
    DeviceId,
    ProjectId,
    SpaceId,
    ChatId,
    ProfileId,
    KeyId,
    ConnectorId,
    ThreadId,
    MessageId,
    EditId,
    DraftId,
    FileId,
    QuestionId,
    SecretRequestId,
    SuggestionId,
    WaitId,
    BlobId,
    ParcelId,
    ClickId,
    PermissionId,
    ArtifactId,
    AutomationId,
    AutomationRunId,
    EventSubscriptionId,
}

impl ChatId {
    pub fn from_project(id: ProjectId) -> Self {
        Self(id.0)
    }

    pub fn as_project(self) -> ProjectId {
        ProjectId(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text_and_keeps_its_time() {
        let id = ThreadId::made_at(1_797_307_202_000);
        assert_eq!(id.to_string().len(), LEN);
        assert_eq!(id.to_string().parse(), Ok(id));
        assert_eq!(id.created_ms(), 1_797_307_202_000);
    }

    #[test]
    fn text_order_is_time_order() {
        let older = ThreadId::made_at(1_000);
        let newer = ThreadId::made_at(2_000);
        assert!(older < newer);
        assert!(older.to_string() < newer.to_string());
    }

    #[test]
    fn rejects_bad_text() {
        for bad in [
            "",
            "short",
            "8ZZZZZZZZZZZZZZZZZZZZZZZZZ",
            "0000000000000000000000000U",
        ] {
            assert_eq!(bad.parse::<ThreadId>(), Err(InvalidId), "{bad}");
        }
    }

    #[test]
    fn a_chat_keeps_the_id_it_had_as_a_project() {
        let project = ProjectId::made_at(1_797_307_202_000);
        let chat = ChatId::from_project(project);
        assert_eq!(chat.to_string(), project.to_string());
        assert_eq!(chat.as_project(), project);
    }

    #[test]
    fn does_not_repeat() {
        let ids: std::collections::HashSet<_> = (0..10_000).map(|_| ThreadId::made_at(1)).collect();
        assert_eq!(ids.len(), 10_000);
    }
}
