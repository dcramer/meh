use crate::{
    id::{ArtifactId, MessageId},
    shown_item::ShownItemRef,
};
use serde::{Deserialize, Serialize};

pub const COORD_SCALE: u16 = 10_000;
pub const MAX_NAME_CHARS: usize = 300;
pub const MAX_LABEL_CHARS: usize = 160;
pub const MAX_SECTION_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(from = "KeptReplyTo")]
pub struct ReplyTo {
    pub to: ReplyTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub part: Option<Box<ReplyPart>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub is_open_only: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub has_snapshot: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ReplyTarget {
    Message {
        id: MessageId,
        seq: u64,
    },
    Block {
        at: ShownItemRef,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
        name: String,
    },
    File {
        path: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
        name: String,
    },
    #[serde(alias = "living_artifact")]
    Artifact {
        id: ArtifactId,
        #[serde(default, skip_serializing_if = "str::is_empty")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
        name: Box<str>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ReplyPart {
    Selection {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        section: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        from: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        to: Option<u32>,
    },
    Prose {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        section: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        line: Option<u32>,
    },
    Lines {
        from: u32,
        to: u32,
    },
    Element {
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        tag: Option<String>,
    },
    Spot {
        x: u16,
        y: u16,
    },
    Area {
        x: u16,
        y: u16,
        width: u16,
        height: u16,
    },
    Mesh {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        node: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        point: Option<[i32; 3]>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct KeptReplyTo {
    #[serde(default)]
    to: Option<ReplyTarget>,
    #[serde(default)]
    part: Option<ReplyPart>,
    #[serde(default)]
    excerpt: String,
    #[serde(default)]
    is_open_only: bool,
    #[serde(default)]
    has_snapshot: bool,
    #[serde(default)]
    message: Option<MessageId>,
    #[serde(default)]
    seq: Option<u64>,
    #[serde(default)]
    is_selection: bool,
}

impl From<KeptReplyTo> for ReplyTo {
    fn from(kept: KeptReplyTo) -> Self {
        let (to, part) = match kept.to {
            Some(to) => (to, kept.part),
            None => match kept.message {
                Some(id) => (
                    ReplyTarget::Message {
                        id,
                        seq: kept.seq.unwrap_or(0),
                    },
                    kept.part.or_else(|| {
                        kept.is_selection.then_some(ReplyPart::Selection {
                            section: None,
                            from: None,
                            to: None,
                        })
                    }),
                ),
                None => (ReplyTarget::Unknown, kept.part),
            },
        };
        Self {
            to,
            part: part.map(Box::new),
            excerpt: kept.excerpt,
            is_open_only: kept.is_open_only,
            has_snapshot: kept.has_snapshot,
        }
    }
}

impl ReplyTo {
    pub fn message(id: MessageId, seq: u64, excerpt: String, is_selection: bool) -> Self {
        Self {
            to: ReplyTarget::Message { id, seq },
            part: is_selection.then(|| {
                Box::new(ReplyPart::Selection {
                    section: None,
                    from: None,
                    to: None,
                })
            }),
            excerpt,
            is_open_only: false,
            has_snapshot: false,
        }
    }

    pub fn block(at: ShownItemRef, name: String, part: Option<ReplyPart>, excerpt: String) -> Self {
        Self {
            to: ReplyTarget::Block { at, name },
            part: part.map(Box::new),
            excerpt,
            is_open_only: false,
            has_snapshot: false,
        }
    }

    pub fn file(path: String, name: String, part: Option<ReplyPart>, excerpt: String) -> Self {
        Self {
            to: ReplyTarget::File { path, name },
            part: part.map(Box::new),
            excerpt,
            is_open_only: false,
            has_snapshot: false,
        }
    }

    pub fn open_block(at: ShownItemRef, name: String) -> Self {
        Self {
            is_open_only: true,
            ..Self::block(at, name, None, String::new())
        }
    }

    pub fn open_file(path: String, name: String) -> Self {
        Self {
            is_open_only: true,
            ..Self::file(path, name, None, String::new())
        }
    }

    pub fn artifact(id: ArtifactId, name: String) -> Self {
        Self {
            to: ReplyTarget::Artifact {
                id,
                name: name.into_boxed_str(),
            },
            part: None,
            excerpt: String::new(),
            is_open_only: false,
            has_snapshot: false,
        }
    }

    pub fn open_artifact(id: ArtifactId, name: String) -> Self {
        Self {
            is_open_only: true,
            ..Self::artifact(id, name)
        }
    }

    pub fn message_target(&self) -> Option<(MessageId, u64)> {
        match self.to {
            ReplyTarget::Message { id, seq } => Some((id, seq)),
            _ => None,
        }
    }

    pub fn is_selection(&self) -> bool {
        matches!(self.part.as_deref(), Some(ReplyPart::Selection { .. }))
    }

    pub fn display_name(&self) -> Option<&str> {
        match &self.to {
            ReplyTarget::Block { name, .. } if !name.is_empty() => Some(name.as_str()),
            ReplyTarget::Artifact { name, .. } if !name.is_empty() => Some(name),
            ReplyTarget::File { name, path } => {
                if !name.is_empty() {
                    Some(name.as_str())
                } else if !path.is_empty() {
                    Some(path.rsplit(['/', '\\']).next().unwrap_or(path))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::Block, event::EventKind};

    #[test]
    fn legacy_message_reply_reads_into_generalized_shape() {
        let message = MessageId::made_at(2);
        let legacy =
            format!(r#"{{"message":"{message}","seq":9,"excerpt":"quoted","is_selection":true}}"#);
        let parsed: ReplyTo = serde_json::from_str(&legacy).unwrap();
        assert_eq!(parsed, ReplyTo::message(message, 9, "quoted".into(), true));

        let legacy_whole = format!(r#"{{"message":"{message}","seq":9,"excerpt":"opening"}}"#);
        let parsed: ReplyTo = serde_json::from_str(&legacy_whole).unwrap();
        assert_eq!(
            parsed,
            ReplyTo::message(message, 9, "opening".into(), false)
        );
    }

    #[test]
    fn unknown_target_and_part_never_break_enclosing_user_message() {
        let future = r#"{
            "kind":"user_message",
            "id":"00000000000000000000000003",
            "content":[{"type":"text","text":"looks good"}],
            "device":null,
            "reply_to":{
                "to":{"is":"canvas","board":"abc"},
                "part":{"is":"stroke","points":[1,2]},
                "excerpt":"fallback words"
            }
        }"#;
        let parsed: EventKind = serde_json::from_str(future).unwrap();
        let EventKind::UserMessage {
            reply_to: Some(reply),
            ..
        } = parsed
        else {
            panic!("{parsed:?}");
        };
        assert_eq!(reply.to, ReplyTarget::Unknown);
        assert_eq!(reply.part.as_deref(), Some(&ReplyPart::Unknown));
        assert_eq!(reply.excerpt, "fallback words");
    }

    #[test]
    fn block_and_file_replies_round_trip() {
        let cases = [
            ReplyTo::message(MessageId::made_at(1), 5, "hi".into(), false),
            ReplyTo::block(
                ShownItemRef { seq: 12, index: 1 },
                "report.md".into(),
                Some(ReplyPart::Prose {
                    section: Some("Trade-offs".into()),
                    line: Some(42),
                }),
                "Option B".into(),
            ),
            ReplyTo::file(
                "src/main.rs".into(),
                "main.rs".into(),
                Some(ReplyPart::Lines { from: 10, to: 14 }),
                "fn main() {}".into(),
            ),
            ReplyTo {
                has_snapshot: true,
                ..ReplyTo::block(
                    ShownItemRef { seq: 20, index: 0 },
                    "render.png".into(),
                    Some(ReplyPart::Area {
                        x: 2000,
                        y: 3000,
                        width: 1500,
                        height: 1200,
                    }),
                    String::new(),
                )
            },
            ReplyTo::open_block(
                ShownItemRef { seq: 21, index: 0 },
                "architecture.html".into(),
            ),
            ReplyTo::artifact(
                ArtifactId::made_at(23),
                "Songs of Syx — Megacity Map".into(),
            ),
            ReplyTo::open_artifact(
                ArtifactId::made_at(23),
                "Songs of Syx — Megacity Map".into(),
            ),
            ReplyTo::block(
                ShownItemRef { seq: 22, index: 0 },
                "rocket.glb".into(),
                Some(ReplyPart::Mesh {
                    name: "Nose".into(),
                    node: Some(3),
                    point: Some([0, 500, -120]),
                }),
                String::new(),
            ),
        ];
        for reply in cases {
            let event = EventKind::UserMessage {
                id: MessageId::made_at(9),
                content: vec![Block::text("change this")],
                device: None,
                queued: false,
                from: None,
                artifact: None,
                reply_to: Some(reply.clone()),
            };
            let json = serde_json::to_string(&event).unwrap();
            let back: EventKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, event);
        }
        let id = ArtifactId::made_at(23);
        let legacy: ReplyTarget = serde_json::from_str(&format!(
            r#"{{"is":"living_artifact","id":"{id}","name":"Map"}}"#
        ))
        .unwrap();
        assert_eq!(
            legacy,
            ReplyTarget::Artifact {
                id,
                name: "Map".into(),
            }
        );
    }
}
