use meh_client::{
    blocks,
    client_state::ClientState,
    conversation::{Came, Conversation, View},
    formatting::sentence,
    query::{SAYS_LOADING_AFTER, USED_AT_MOST_EVERY_MS, Version, thread_version},
    webview_inbound::{BlockRef, GalleryItem},
};
use meh_proto::{
    cards::Kind, content::Block, event::Event, id::ThreadId, shown_item::ShownItemRef,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

const FILE_PREFIX: &str = "file:";
const GALLERY_PREFIX: &str = "gallery:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShownId {
    Block(ShownItemRef),
    File(String),
    Gallery(String),
}

impl ShownId {
    pub fn as_block(&self) -> Option<ShownItemRef> {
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
        Some(Self::Block(ShownItemRef {
            seq: seq.parse().ok()?,
            index: index.parse().ok()?,
        }))
    }
}

impl std::fmt::Display for ShownId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Block(ShownItemRef { seq, index }) => write!(f, "{seq}.{index}"),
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
    is_live_file: bool,
    seen_version: Option<Version>,
    last_refresh_at: Option<Instant>,
    pending_refresh: bool,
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
            is_live_file: false,
            seen_version: None,
            last_refresh_at: None,
            pending_refresh: false,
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
        let seen_version = Some(thread_version(&board.index, its.thread));
        page.open_file(link, its.thread, path, mime, size);
        Some(Self {
            its,
            page,
            came,
            since: Instant::now(),
            told: Value::Null,
            is_live_file: true,
            seen_version,
            last_refresh_at: None,
            pending_refresh: false,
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
        let is_live_file = items
            .iter()
            .any(|item| matches!(item, GalleryItem::File { .. }));
        let seen_version = is_live_file.then(|| thread_version(&board.index, its.thread));
        page.open_gallery(link, its.thread, items, at, known);
        Some(Self {
            its,
            page,
            came,
            since: Instant::now(),
            told: Value::Null,
            is_live_file,
            seen_version,
            last_refresh_at: None,
            pending_refresh: false,
        })
    }

    pub fn follow_thread(&mut self, board: &ClientState, can_refresh: bool, now: Instant) {
        if !self.is_live_file || !can_refresh {
            return;
        }
        let version = thread_version(&board.index, self.its.thread);
        if self.seen_version.as_ref() == Some(&version) {
            self.pending_refresh = false;
            return;
        }
        let min_interval = Duration::from_millis(USED_AT_MOST_EVERY_MS);
        if let Some(last) = self.last_refresh_at
            && now.saturating_duration_since(last) < min_interval
        {
            self.pending_refresh = true;
            return;
        }
        self.pending_refresh = false;
        self.seen_version = Some(version);
        self.last_refresh_at = Some(now);
        self.page.refresh_file();
    }

    pub fn reconnected(&mut self) {
        if !self.is_live_file {
            return;
        }
        self.seen_version = None;
        self.last_refresh_at = None;
        self.pending_refresh = false;
    }

    pub fn refreshes_in(&self, now: Instant) -> Option<Duration> {
        if !self.pending_refresh {
            return None;
        }
        let min_interval = Duration::from_millis(USED_AT_MOST_EVERY_MS);
        let elapsed = self
            .last_refresh_at
            .map_or(min_interval, |last| now.saturating_duration_since(last));
        Some(min_interval.saturating_sub(elapsed))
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
        let ShownItemRef { seq, index } = self.thing.as_block()?;
        Some(BlockRef { seq, index })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::{
        client_state::Stores,
        conversation::Own,
        domain_proxy::DomainProxy,
        link::{BoxFuture, Fake, Link, Pretends, Since, Told},
        thread_cache::ThreadCache,
        webview_outbound::{Host, Platform},
    };
    use meh_link::{
        api::{
            Endpoint as _, Frame, Index, Listed, News, ThreadNews,
            endpoint::File as EndpointFile,
            files::{About, GetFile},
            screen::FollowScreen,
            terminals::TerminalNews,
            threads::SearchThreads,
        },
        client::{ClientError, Paired},
        keys::DeviceKey,
        pairing::Bytes,
        search::Results,
    };
    use meh_proto::{
        content::Data,
        id::{BlobId, DeviceId, ProfileId, ProjectId},
    };
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc::unbounded_channel;

    struct SilentView;
    impl View for SilentView {
        fn run(&self, _: &str) {}
        fn reload(&self) {}
    }

    struct FileGateway {
        paired: Paired,
        mark: Mutex<String>,
        bytes: Mutex<Vec<u8>>,
        requests: Mutex<Vec<GetFile>>,
    }

    impl FileGateway {
        fn new(mark: &str, bytes: &[u8]) -> Arc<Self> {
            let paired = Paired {
                gateway: DeviceId::made_at(1),
                gateway_name: "test".into(),
                gateway_key: DeviceKey::generate().public(),
                device: DeviceId::made_at(2),
                addresses: vec![],
                certificate: Bytes(vec![]),
            };
            Arc::new(Self {
                paired,
                mark: Mutex::new(mark.to_owned()),
                bytes: Mutex::new(bytes.to_vec()),
                requests: Mutex::new(vec![]),
            })
        }

        fn set(&self, mark: &str, bytes: &[u8]) {
            *self.mark.lock().unwrap() = mark.to_owned();
            *self.bytes.lock().unwrap() = bytes.to_vec();
        }

        fn requests(&self) -> Vec<GetFile> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Fake for FileGateway {
        fn paired(&self) -> &Paired {
            &self.paired
        }

        fn ask(&self, _: &'static str, _: Value) -> BoxFuture<Result<Value, ClientError>> {
            Box::pin(async { Err(ClientError::Lost) })
        }

        fn file(&self, _: &'static str, _: Value) -> BoxFuture<Result<EndpointFile, ClientError>> {
            unreachable!()
        }

        fn passed(&self, name: &'static str, body: Value) -> Result<Pretends, ClientError> {
            assert_eq!(name, GetFile::NAME);
            let asked: GetFile = serde_json::from_value(body).unwrap();
            self.requests.lock().unwrap().push(asked.clone());
            let mark = self.mark.lock().unwrap().clone();
            let bytes = self.bytes.lock().unwrap().clone();
            let size = bytes.len() as u64;
            let same = !asked.mark.is_empty() && asked.mark == mark && asked.from <= size;
            let from = if same { asked.from } else { 0 };
            let tail = bytes[from as usize..].to_vec();
            let parts = if tail.is_empty() { vec![] } else { vec![tail] };
            Ok(Pretends {
                about: About {
                    name: asked.link,
                    mime: "application/pdf".into(),
                    size,
                    mark,
                    from,
                    len: asked.len,
                    is_original: false,
                },
                parts: parts.into_iter(),
                each_takes: Duration::ZERO,
            })
        }

        fn follow(&self) -> UnboundedReceiver<Told> {
            unreachable!()
        }

        fn follow_thread(&self, _: ThreadId, _: Since) -> UnboundedReceiver<ThreadNews> {
            let (_tx, rx) = unbounded_channel();
            rx
        }

        fn frame(&self, _: &FollowScreen) -> Option<Frame> {
            None
        }

        fn search(&self, _: &SearchThreads) -> UnboundedReceiver<Result<Results, ClientError>> {
            unreachable!()
        }

        fn follow_terminal(&self, _: DeviceId, _: &str) -> UnboundedReceiver<TerminalNews> {
            unreachable!()
        }
    }

    fn test_page(stores: &Stores) -> (Conversation<SilentView>, UnboundedReceiver<Came>) {
        let own = Own {
            host: Host {
                platform: Platform::Mobile,
                runs_pages: true,
            },
            frames: "meh-app://frame/".into(),
            gates: DomainProxy::raise().gates(),
            this_device: "this phone",
            traces: false,
        };
        Conversation::new(SilentView, own, ThreadCache::on(&stores.local))
    }

    fn test_board(
        gateway: Arc<FileGateway>,
    ) -> (
        ClientState,
        ThreadId,
        (Conversation<SilentView>, UnboundedReceiver<Came>),
    ) {
        let stores = Stores::memory();
        let page = test_page(&stores);
        let (mut board, _happened) = ClientState::new(stores);
        let link = Link::fake(gateway, tokio::runtime::Handle::current());
        board.connects(link);
        let thread = ThreadId::made_at(1);
        let mut index = Index::default();
        let summary = meh_testing::thread_summary("Test", ProfileId::made_at(1), 0);
        index.threads.insert(
            thread,
            Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary),
        );
        board.hears(News::All {
            index: Box::new(index),
        });
        (board, thread, page)
    }

    fn blob_id(large: &Large<SilentView>) -> BlobId {
        match large.page.only().unwrap() {
            Block::Resource {
                data: Data::Blob { id, .. },
                ..
            } => *id,
            other => panic!("expected resource blob, got {other:?}"),
        }
    }

    #[test]
    fn shown_ids_round_trip_for_blocks_files_and_galleries() {
        for (id, text) in [
            (ShownId::Block(ShownItemRef { seq: 8, index: 2 }), "8.2"),
            (ShownId::File("/tmp/pawn.glb".into()), "file:/tmp/pawn.glb"),
            (ShownId::Gallery("3".into()), "gallery:3"),
        ] {
            let encoded = serde_json::to_value(&id).unwrap();
            assert_eq!(encoded, json!(text));
            let decoded: ShownId = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, id);
        }
    }

    #[tokio::test]
    async fn live_file_follows_thread_seq_with_throttling_and_reconnect_reset() {
        let gateway = FileGateway::new("m1", b"v1");
        let (mut board, thread, page) = test_board(gateway.clone());
        let opens = Opens {
            thread,
            thing: ShownId::File("report.pdf".into()),
        };
        let mut large = Large::new_file(
            &board,
            opens,
            "report.pdf".into(),
            "application/pdf".into(),
            2,
            page,
        )
        .unwrap();
        let first_blob = blob_id(&large);
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        large
            .page
            .serves()
            .media(&format!("/blob/{thread}/{first_blob}"), move |result| {
                let _ = done_tx.send(result.unwrap().1);
            });
        assert_eq!(done_rx.await.unwrap(), b"v1");
        assert_eq!(gateway.requests().len(), 1);

        let t0 = Instant::now();
        let v0 = large.seen_version.clone();

        large.follow_thread(&board, true, t0);
        assert_eq!(large.last_refresh_at, None);
        assert_eq!(large.refreshes_in(t0), None);
        assert_eq!(gateway.requests().len(), 1);

        gateway.set("m2", b"v2-updated");
        board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().summary.seq += 1;
        });
        large.follow_thread(&board, false, t0);
        assert_eq!(large.seen_version, v0);
        assert_eq!(gateway.requests().len(), 1);

        large.follow_thread(&board, true, t0);
        let v1 = large.seen_version.clone();
        assert_ne!(v1, v0);
        assert_eq!(large.last_refresh_at, Some(t0));
        assert_eq!(large.refreshes_in(t0), None);
        let came = meh_testing::soon(large.comes()).await;
        large.page.came(came, &board);
        let second_blob = blob_id(&large);
        assert_ne!(second_blob, first_blob);
        assert_eq!(gateway.requests().len(), 2);
        assert_eq!(gateway.requests()[1].mark, "m1");

        board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().summary.seq += 1;
        });
        let t1 = t0 + Duration::from_millis(500);
        large.follow_thread(&board, true, t1);
        assert_eq!(large.seen_version, v1);
        assert_eq!(
            large.refreshes_in(t1),
            Some(Duration::from_millis(USED_AT_MOST_EVERY_MS - 500))
        );
        assert_eq!(gateway.requests().len(), 2);

        let t2 = t0 + Duration::from_millis(USED_AT_MOST_EVERY_MS);
        large.follow_thread(&board, true, t2);
        let v2 = large.seen_version.clone();
        assert_ne!(v2, v1);
        assert_eq!(large.last_refresh_at, Some(t2));
        assert_eq!(large.refreshes_in(t2), None);
        let came = meh_testing::soon(large.comes()).await;
        large.page.came(came, &board);
        assert_eq!(gateway.requests().len(), 3);
        assert_eq!(gateway.requests()[2].mark, "m2");

        large.reconnected();
        assert_eq!(large.seen_version, None);
        assert_eq!(large.last_refresh_at, None);
        let t3 = t2 + Duration::from_millis(10);
        large.follow_thread(&board, true, t3);
        assert_eq!(large.seen_version, v2);
        assert_eq!(large.last_refresh_at, Some(t3));
        let came = meh_testing::soon(large.comes()).await;
        large.page.came(came, &board);
        assert_eq!(gateway.requests().len(), 4);
    }

    #[tokio::test]
    async fn block_snapshot_and_block_only_gallery_do_not_track_live_file_refresh() {
        let gateway = FileGateway::new("m1", b"v1");
        let (mut board, thread, page) = test_board(gateway.clone());
        let opens = Opens {
            thread,
            thing: ShownId::Block(ShownItemRef { seq: 1, index: 0 }),
        };
        let mut large = Large::new(&board, opens, None, page).unwrap();
        assert!(!large.is_live_file);
        board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().summary.seq += 1;
        });
        large.reconnected();
        large.follow_thread(&board, true, Instant::now());
        assert_eq!(large.last_refresh_at, None);

        let (board, thread, page) = test_board(gateway.clone());
        let block_gallery = Large::new_gallery(
            &board,
            Opens {
                thread,
                thing: ShownId::Gallery("1".into()),
            },
            vec![GalleryItem::Block {
                at: BlockRef { seq: 1, index: 0 },
            }],
            0,
            vec![],
            page,
        )
        .unwrap();
        assert!(!block_gallery.is_live_file);

        let (board, thread, page) = test_board(gateway);
        let mixed_gallery = Large::new_gallery(
            &board,
            Opens {
                thread,
                thing: ShownId::Gallery("2".into()),
            },
            vec![
                GalleryItem::Block {
                    at: BlockRef { seq: 1, index: 0 },
                },
                GalleryItem::File {
                    path: "chart.png".into(),
                    mime: Some("image/png".into()),
                    bytes: Some(12),
                },
            ],
            0,
            vec![],
            page,
        )
        .unwrap();
        assert!(mixed_gallery.is_live_file);
    }
}
