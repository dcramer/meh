use super::{Between, Gateway, Network, Seen};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use meh_client::{
    client_state::{ClientState, Happened, Stores},
    drafts::Of,
    link::Link,
    outbox::is_starting,
    query::{Fresh, LiveQuery, Query, Shows},
    spaces::{Document, Edited, Memory},
};
use meh_link::{
    api::{
        Index, News, SpaceSummary, WorkerInfo,
        spaces::{
            GetSpaceBrief, GetSpaceMemory, PutSpaceMemory, SendToSpace, SentToSpace, SpaceBrief,
            SpaceMemory, refs,
        },
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device, Profile},
};
use meh_proto::{
    content::Block,
    id::{DeviceId, ProfileId, SpaceId, ThreadId},
    profile::{Account, Harness},
};
use meh_testing::{TestDir, quickly};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Default)]
pub struct Kept {
    memory: SpaceMemory,
    sent: Vec<SendToSpace>,
    answers_late: bool,
}

async fn brief() -> Json<SpaceBrief> {
    Json(SpaceBrief {
        content_hash: "b1".into(),
        text: "Keep the house running.".into(),
        rendered_preview: "# Home".into(),
    })
}

async fn saves_memory(State(seen): State<Arc<Seen>>) -> Json<SpaceMemory> {
    let mut space = seen.space.lock().unwrap();
    space.answers_late = true;
    space.memory = SpaceMemory {
        content_hash: "m2".into(),
        ..live("- eggs")
    };
    Json(space.memory.clone())
}

async fn memory(State(seen): State<Arc<Seen>>) -> Json<SpaceMemory> {
    let answers_late = seen.space.lock().unwrap().answers_late;
    if answers_late {
        std::future::pending::<()>().await;
    }
    Json(seen.space.lock().unwrap().memory.clone())
}

async fn message(
    State(seen): State<Arc<Seen>>,
    Json(asked): Json<serde_json::Value>,
) -> Result<Json<SentToSpace>, StatusCode> {
    let mut asked = asked;
    asked["space"] = serde_json::to_value(home().0).unwrap();
    let asked = serde_json::from_value(asked).map_err(|_| StatusCode::BAD_REQUEST)?;
    seen.space.lock().unwrap().sent.push(asked);
    let thread = home().1.thread_id;
    Ok(Json(SentToSpace { thread }))
}

pub fn routes() -> Router<Arc<Seen>> {
    Router::new()
        .route("/v2/spaces/{space}/brief", get(brief))
        .route("/v2/spaces/{space}/memory", get(memory).put(saves_memory))
        .route("/v2/spaces/{space}/messages", post(message))
}

fn worker() -> DeviceId {
    "00000000000000000000000003".parse().unwrap()
}

fn profile() -> ProfileId {
    "00000000000000000000000004".parse().unwrap()
}

fn home() -> (SpaceId, SpaceSummary) {
    let thread_id: ThreadId = "00000000000000000000000006".parse().unwrap();
    let its = SpaceSummary {
        thread_id,
        owner_device_id: worker(),
        name: "Home".into(),
        group: None,
        icon: None,
        linked_projects: Default::default(),
        inputs_rev: 1,
        has_begun: false,
        unavailable: false,
        deleting: false,
        memory_hash: None,
        files_rev: 0,
    };
    ("00000000000000000000000005".parse().unwrap(), its)
}

fn index(is_online: bool) -> Index {
    let mut index = Index::default();
    let device = Device::new(
        "atlas".into(),
        DeviceKind::Computer,
        DeviceKey::generate().public(),
    );
    index.state.devices.insert(worker(), device);
    let its = Profile {
        name: "Claude".into(),
        harness: Harness::ClaudeCode,
        account: Account::key("sk-1234"),
        group: None,
    };
    index.state.profiles.insert(profile(), its);
    let mut info = WorkerInfo {
        online: is_online,
        ..WorkerInfo::default()
    };
    info.spaces.is_supported = true;
    index.workers.insert(worker(), info);
    index.spaces = [home()].into();
    index.state.spaces = refs(&index.spaces);
    index
}

struct App {
    board: ClientState,
    happened: UnboundedReceiver<Happened>,
}

impl App {
    fn open(folder: &TestDir, link: Link) -> Self {
        let (board, happened) = ClientState::new(Stores::open(folder).unwrap());
        let mut app = Self { board, happened };
        app.board.connects(link);
        app.board.recalls();
        app
    }

    fn hears(&mut self, is_online: bool) {
        let index = Box::new(index(is_online));
        self.board.hears(News::All { index });
    }

    async fn until(&mut self, is_it: impl Fn(&Self) -> bool) {
        while !is_it(self) {
            let happened = self.happened.recv().await.unwrap();
            self.board.happened(happened);
        }
    }

    async fn shown<K: Query>(&mut self, its: &LiveQuery<K>) -> Shows<K::Answer> {
        self.until(|_| matches!(its.now(), Shows::Here { is, .. } if is == Fresh::Now))
            .await;
        its.now()
    }
}

fn live(text: &str) -> SpaceMemory {
    SpaceMemory {
        text: text.into(),
        content_hash: "m1".into(),
        is_live: true,
        as_of_ms: Some(1_797_300_000_000),
        ..SpaceMemory::default()
    }
}

#[tokio::test]
async fn a_brief_and_memory_are_there_at_once_after_a_restart_with_the_gateway_frozen() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        gateway.seen.space.lock().unwrap().memory = live("- milk");
        let between = Between::open(&gateway).await;
        let link = || gateway.link(&[&between.address]);
        let folder = TestDir::new();
        let space = home().0;
        let (brief, memory) = (GetSpaceBrief { space }, GetSpaceMemory { space });

        let mut app = App::open(&folder, link());
        app.hears(true);
        let (shown_brief, shown_memory) = (app.board.shows(brief), app.board.shows(memory));
        app.shown(&shown_brief).await;
        let seen = app.shown(&shown_memory).await;
        assert_eq!(seen.is(), Fresh::Now);
        let is = Memory::now(&app.board.index, &shown_memory);
        assert!(matches!(is, Memory::Live { .. }), "{is:?}");
        app.board.finish_keeping();
        drop(app);

        between.network.send_replace(Network::NoAnswers);
        let app = App::open(&folder, link());
        let started = Instant::now();
        let text = app.board.shows(brief).now().answer().unwrap().text.clone();
        assert_eq!(text, "Keep the house running.");
        let shown = app.board.shows(memory);
        let kept = shown.now();
        assert!(started.elapsed() < Duration::from_millis(100));
        assert_eq!(kept.answer().unwrap().text, "- milk");
        assert_ne!(kept.is(), Fresh::Now);
        let is = Memory::now(&app.board.index, &shown);
        assert!(matches!(is, Memory::Snapshot { .. }), "{is:?}");
        assert_eq!(app.board.index.spaces[&space].name, "Home");
    })
    .await;
}

#[tokio::test]
async fn what_you_saved_is_there_after_a_restart_even_if_nothing_was_read_since() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        gateway.seen.space.lock().unwrap().memory = live("- milk");
        let link = || gateway.link(&[&gateway.address]);
        let folder = TestDir::new();
        let memory = GetSpaceMemory { space: home().0 };
        let mut app = App::open(&folder, link());
        app.hears(true);
        let shown = app.board.shows(memory);
        app.shown(&shown).await;
        let _saving = app.board.does(PutSpaceMemory {
            space: memory.space,
            text: "- eggs".into(),
            expected_hash: "m1".into(),
        });
        let is_saved = |_: &App| shown.now().answer().is_some_and(|its| its.text == "- eggs");
        app.until(is_saved).await;
        app.board.finish_keeping();
        drop((shown, app));

        let app = App::open(&folder, link());
        let shown = app.board.shows(memory);
        let is = Memory::now(&app.board.index, &shown);
        let Memory::Snapshot { memory, .. } = is else {
            panic!("{is:?}");
        };
        assert_eq!((&*memory.text, &*memory.content_hash), ("- eggs", "m2"));
    })
    .await;
}

#[tokio::test]
async fn memory_of_a_device_thats_offline_is_a_snapshot_or_nothing_but_never_an_empty_file() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let folder = TestDir::new();
        let memory = GetSpaceMemory { space: home().0 };
        let mut app = App::open(&folder, gateway.link(&[&gateway.address]));
        app.hears(false);
        let shown = app.board.shows(memory);
        app.shown(&shown).await;
        let is = Memory::now(&app.board.index, &shown);
        let Memory::Unknown { why } = is else {
            panic!("{is:?}");
        };
        assert!(why.starts_with("atlas is offline."), "{why}");

        gateway.seen.space.lock().unwrap().memory = SpaceMemory {
            is_live: false,
            ..live("- milk")
        };
        drop(shown);
        let mut again = App::open(&TestDir::new(), gateway.link(&[&gateway.address]));
        again.hears(false);
        let shown = again.board.shows(memory);
        again.shown(&shown).await;
        let is = Memory::now(&again.board.index, &shown);
        let Memory::Snapshot { memory, says } = is else {
            panic!("{is:?}");
        };
        assert_eq!(memory.text, "- milk");
        assert!(says.starts_with("As of "), "{says}");
        assert!(says.ends_with("atlas is offline."), "{says}");
    })
    .await;
}

#[tokio::test]
async fn the_first_message_waits_through_a_restart_and_goes_with_the_same_id() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let between = Between::open(&gateway).await;
        let link = || gateway.link(&[&between.address]);
        let folder = TestDir::new();
        let (space, its) = home();
        let thread = its.thread_id;

        let mut app = App::open(&folder, link());
        app.hears(true);
        let listed = &app.board.index.threads[&thread];
        assert!(is_starting(listed), "you can write in an empty space");
        assert_eq!(listed.summary.profile, profile());
        app.board.is_cut_off();
        let said = vec![Block::text("The boiler was serviced")];
        let id = app.board.write(thread, said).unwrap();
        app.board.finish_keeping();
        drop(app);

        let mut app = App::open(&folder, link());
        assert!(
            app.board.index.threads.contains_key(&thread),
            "from this device"
        );
        assert_eq!(app.board.unsent(thread).len(), 1);
        app.hears(false);
        let waits = app.board.unsent(thread)[0].waits_for.clone();
        assert_eq!(waits.as_deref(), Some("atlas"), "its device is offline");
        assert!(gateway.seen.space.lock().unwrap().sent.is_empty());

        app.hears(true);
        app.until(|app| !app.board.outbox().holds(id)).await;
        let sent = gateway.seen.space.lock().unwrap().sent.clone();
        let [first] = &sent[..] else {
            panic!("{sent:?}");
        };
        assert_eq!((first.space, first.id), (space, id));
        assert_eq!(first.profile, Some(profile()));
        assert!(first.choice.is_some());
    })
    .await;
}

#[tokio::test]
async fn whats_typed_for_a_space_survives_a_restart_while_offline() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let link = || gateway.link(&[&gateway.address]);
        let folder = TestDir::new();
        let thread = home().1.thread_id;
        let mut app = App::open(&folder, link());
        app.hears(true);
        app.board.is_cut_off();
        let edited = Edited {
            base_hash: "b1".into(),
            text: "Keep the garden too.".into(),
        };
        let brief = Document::Brief.draft(thread);
        app.board.types(&brief, &edited.as_draft());
        app.board.types(&Of::Thread(thread), "Did you water it?");
        app.board.finish_keeping();
        drop(app);

        let mut app = App::open(&folder, link());
        app.hears(true);
        let drafts = app.board.drafts();
        assert_eq!(Edited::read(drafts.text(&brief)), Some(edited));
        assert_eq!(drafts.text(&Of::Thread(thread)), "Did you water it?");
    })
    .await;
}
