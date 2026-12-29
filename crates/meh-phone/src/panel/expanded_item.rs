use meh_client::{
    blocks,
    client_state::ClientState,
    conversation::{Came, Conversation, View},
    formatting::sentence,
    query::SAYS_LOADING_AFTER,
    webview_inbound::{BlockRef, GalleryItem},
};
use meh_proto::{artifact::ArtifactRef, cards::Kind, content::Block, event::Event, id::ThreadId};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Value, json};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedReceiver;

const FILE_PREFIX: &str = "file:";
const GALLERY_PREFIX: &str = "gallery:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShownId {
    Block(ArtifactRef),
    File(String),
    Gallery(String),
}

impl ShownId {
    pub fn as_block(&self) -> Option<ArtifactRef> {
        match self {
            Self::Block(at) => Some(*at),
            Self::File(_) | Self::Gallery(_) => None,
        }
    }

    pub fn parse_str(text: &str) -> Option<Self> {
        if let Some(path) = text.strip_prefix(FILE_PREFIX) {
            return (!path.is_empty()).then(|| Self::File(path.to_owned()));
        }
        if let Some(id) = text.strip_prefix(GALLERY_PREFIX) {
            return (!id.is_empty()).then(|| Self::Gallery(id.to_owned()));
        }
        let (seq, index) = text.split_once('.')?;
        Some(Self::Block(ArtifactRef {
            seq: seq.parse().ok()?,
            index: index.parse().ok()?,
        }))
    }
}

impl std::fmt::Display for ShownId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Block(ArtifactRef { seq, index }) => write!(f, "{seq}.{index}"),
            Self::File(path) => write!(f, "{FILE_PREFIX}{path}"),
            Self::Gallery(id) => write!(f, "{GALLERY_PREFIX}{id}"),
        }
    }
}

impl Serialize for ShownId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ShownId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse_str(&text).ok_or_else(|| de::Error::custom("not a shown thing"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Opens {
    pub thread: ThreadId,
    pub thing: ShownId,
}

pub struct Large<V> {
    pub its: Opens,
    pub page: Conversation<V>,
    came: UnboundedReceiver<Came>,
    since: Instant,
    told: Value,
}

impl<V: View> Large<V> {
    pub fn new(
        board: &ClientState,
        its: Opens,
        known: Option<Event>,
        (mut page, came): (Conversation<V>, UnboundedReceiver<Came>),
    ) -> Option<Self> {
        let link = board.link.as_ref()?;
        let at = its.at()?;
        page.open_only(link, its.thread, at, known);
        Some(Self {
            its,
            page,
            came,
            since: Instant::now(),
            told: Value::Null,
        })
    }

    pub fn new_file(
        board: &ClientState,
        its: Opens,
        path: String,
        mime: String,
        size: u64,
        (mut page, came): (Conversation<V>, UnboundedReceiver<Came>),
    ) -> Option<Self> {
        let link = board.link.as_ref()?;
        page.open_file(link, its.thread, path, mime, size);
        Some(Self {
            its,
            page,
            came,
            since: Instant::now(),
            told: Value::Null,
        })
    }

    pub fn new_gallery(
        board: &ClientState,
        its: Opens,
        items: Vec<GalleryItem>,
        at: usize,
        known: Vec<Event>,
        (mut page, came): (Conversation<V>, UnboundedReceiver<Came>),
    ) -> Option<Self> {
        let link = board.link.as_ref()?;
        page.open_gallery(link, its.thread, items, at, known);
        Some(Self {
            its,
            page,
            came,
            since: Instant::now(),
            told: Value::Null,
        })
    }

    pub async fn comes(&mut self) -> Came {
        match self.came.recv().await {
            Some(came) => came,
            None => std::future::pending().await,
        }
    }

    pub fn is(&self, thing: &ShownId) -> bool {
        &self.its.thing == thing
    }

    pub fn news(&mut self) -> Option<Value> {
        let is_here = self.page.shows_only_one();
        let trouble = self.page.cant_show().map(sentence);
        let is_slow = !is_here && trouble.is_none() && self.since.elapsed() >= SAYS_LOADING_AFTER;
        let can_save = match &self.its.thing {
            ShownId::Block(_) => {
                !self.page.went_with_its_thread() && self.page.only().is_some_and(saves)
            }
            ShownId::File(_) => self
                .page
                .only()
                .is_some_and(|block| Kind::of(block) != Kind::Picture),
            ShownId::Gallery(_) => false,
        };
        let now = json!({
            "heard": "thing",
            "thread": self.its.thread,
            "thing": self.its.thing,
            "saves": can_save,
            "trouble": trouble,
            "is_loading": is_slow,
        });
        (self.told != now).then(|| {
            self.told.clone_from(&now);
            now
        })
    }
}

fn saves(block: &Block) -> bool {
    let has_its_own = Kind::of(block) == Kind::Picture;
    !has_its_own && blocks::saved(block).is_some()
}

impl Opens {
    pub fn at(&self) -> Option<BlockRef> {
        let ArtifactRef { seq, index } = self.thing.as_block()?;
        Some(BlockRef { seq, index })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_ids_round_trip_for_blocks_files_and_galleries() {
        for (id, text) in [
            (ShownId::Block(ArtifactRef { seq: 8, index: 2 }), "8.2"),
            (ShownId::File("/tmp/pawn.glb".into()), "file:/tmp/pawn.glb"),
            (ShownId::Gallery("3".into()), "gallery:3"),
        ] {
            let encoded = serde_json::to_value(&id).unwrap();
            assert_eq!(encoded, json!(text));
            let decoded: ShownId = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, id);
        }
    }
}
