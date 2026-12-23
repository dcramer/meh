use super::*;
use crate::{
    board::Stores,
    connectors::OffersFor,
    link::{self, Fake, Since},
    sidebar::tests::summary,
    things::ThingsIn,
};
use meh_link::{
    api::{
        ErrorCode, Frame, Listed, ThreadNews,
        connectors::Offers,
        endpoint::File,
        guide::{GetProjectGuide, ProjectGuide},
        screen::FollowScreen,
        terminals::TerminalNews,
        threads::SearchThreads,
        threads::{LookInFolder, ThingPage},
        tools::GetConnectorTools,
    },
    client::Paired,
    keys::DeviceKey,
    pairing::Bytes,
    search::Results,
    shared::{For, Whose},
};
use meh_proto::{
    folder::{Found, Look},
    id::{ConnectorId, DeviceId, ProjectId},
    thing::{At, Kind, Thing},
};
use serde_json::{Value, json};
use std::collections::VecDeque;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

impl Reads for LookInFolder {}

const NOW: u64 = 1_797_300_000_000;

fn thread() -> ThreadId {
    "00000000000000000000000001".parse().unwrap()
}

#[derive(Default)]
struct Says(Mutex<VecDeque<Result<Value>>>, Mutex<Vec<&'static str>>);

struct Gateway {
    paired: Paired,
    says: Arc<Says>,
}

impl Fake for Gateway {
    fn paired(&self) -> &Paired {
        &self.paired
    }

    fn ask(&self, name: &'static str, _: Value) -> BoxFuture<Result<Value>> {
        self.says.1.lock().unwrap().push(name);
        let next = self.says.0.lock().unwrap().pop_front();
        Box::pin(async move { next.unwrap_or(Err(ClientError::Lost)) })
    }

    fn file(&self, _: &'static str, _: Value) -> BoxFuture<Result<File>> {
        unreachable!()
    }

    fn follow(&self) -> UnboundedReceiver<link::Told> {
        unreachable!()
    }

    fn follow_thread(&self, _: ThreadId, _: Since) -> UnboundedReceiver<ThreadNews> {
        unreachable!()
    }

    fn frame(&self, _: &FollowScreen) -> Option<Frame> {
        unreachable!()
    }

    fn search(&self, _: &SearchThreads) -> UnboundedReceiver<Result<Results>> {
        unreachable!()
    }

    fn follow_terminal(&self, _: DeviceId, _: &str) -> UnboundedReceiver<TerminalNews> {
        unreachable!()
    }
}

struct Bench {
    store: Store,
    link: Link,
    says: Arc<Says>,
    index: Index,
    has_the_list: bool,
    told: UnboundedReceiver<Told>,
    now: u64,
}

impl Bench {
    fn on(cache: &Cache) -> Self {
        let says = Arc::<Says>::default();
        let paired = Paired {
            device: DeviceId::made_at(1),
            gateway: DeviceId::made_at(2),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "atlas".into(),
            addresses: vec![],
            certificate: Bytes(vec![]),
        };
        let gateway = Gateway {
            paired,
            says: says.clone(),
        };
        let link = Link::fake(Arc::new(gateway), tokio::runtime::Handle::current());
        let (tells, told) = unbounded_channel();
        Self {
            store: Store::on(cache, move |it| drop(tells.send(it))),
            link,
            says,
            index: Index::default(),
            has_the_list: true,
            told,
            now: NOW,
        }
    }

    fn changes(&mut self, title: &str) {
        let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
        let listed = Listed::new(worker, project, summary(title));
        self.index.threads.insert(thread(), listed);
    }

    fn will_say(&self, answer: Value) {
        self.says.0.lock().unwrap().push_back(Ok(answer));
    }

    fn asked(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.says.1.lock().unwrap())
    }

    async fn goes_on(&mut self) -> Vec<&'static str> {
        self.now += 120_000;
        for asked in self.next().asks {
            asked.await;
        }
        self.hears();
        self.asked()
    }

    fn next(&self) -> Next {
        self.store
            .asks(&self.index, self.has_the_list, Some(&self.link), self.now)
    }

    fn hears(&mut self) {
        while let Ok(told) = self.told.try_recv() {
            if let Told::Came(came) = told {
                self.store.came(*came, None, self.now);
            }
        }
    }

    fn will_refuse(&self) {
        let refused = ClientError::Refused {
            code: ErrorCode::Refused,
            message: "no".into(),
        };
        self.says.0.lock().unwrap().push_back(Err(refused));
    }
}

fn here<T: Clone>(shows: Shows<T>) -> (T, Fresh) {
    match shows {
        Shows::Here { answer, is } => ((*answer).clone(), is),
        _ => panic!("it isn't here"),
    }
}

#[derive(Clone, PartialEq)]
struct PanelOf {
    thread: ThreadId,
    at: &'static str,
}

impl Knowable for PanelOf {
    type Answer = String;

    const NAME: &'static str = "Panel";

    fn key(&self) -> String {
        format!("{} {}", self.thread, self.at)
    }

    fn version(&self, index: &Index) -> Version {
        Version::newest_of(
            index
                .threads
                .get(&self.thread)
                .map(|its| &its.summary.title),
        )
    }

    fn goes_with(&self) -> Option<ThreadId> {
        Some(self.thread)
    }

    fn ask(&self, _: &Index, gets: Gets<String>) -> BoxFuture<Result<String>> {
        let (thread, look) = (
            self.thread,
            Look::Read {
                path: self.at.into(),
            },
        );
        Box::pin(async move {
            let asked = LookInFolder { thread, look };
            let seen = gets.ask(asked).await?;
            match seen.found {
                Found::Answer(text) => Ok(text.as_str().unwrap_or_default().to_owned()),
                Found::Gone | Found::Failed(_) => Err(ClientError::GaveUp("it's gone".into())),
            }
        })
    }
}

fn file(at: &'static str) -> PanelOf {
    PanelOf {
        thread: thread(),
        at,
    }
}

fn found(text: &str) -> Value {
    json!({"stamp": text, "found": {"answer": text}})
}

#[tokio::test]
async fn a_panel_is_there_after_a_restart_without_a_gateway_and_says_how_old_it_is() {
    let cache = Cache::memory();
    let mut before = Bench::on(&cache);
    before.store.is_back();
    let shown = before.store.shows(file("a.rs"));
    assert_eq!(shown.now(), Shows::NotYet { is_slow: false });
    before.will_say(found("one"));
    before.goes_on().await;
    assert_eq!(here(shown.now()), ("one".into(), Fresh::Now));

    let mut after = Bench::on(&cache);
    let shown = after.store.shows(file("a.rs"));
    assert_eq!(here(shown.now()), ("one".into(), Fresh::Coming));
    after.store.is_cut_off(Some("Can't reach atlas.".into()));
    assert!(matches!(here(shown.now()).1, Fresh::AsOf(_)));
    let never = after.store.shows(file("b.rs"));
    assert!(
        matches!(never.now(), Shows::Not { .. }),
        "it never says it's empty"
    );
    assert!(after.goes_on().await.is_empty());

    after.store.is_back();
    after.will_say(found("b"));
    after.will_say(found("two"));
    after.goes_on().await;
    assert_eq!(here(shown.now()), ("two".into(), Fresh::Now));
    assert_eq!(here(never.now()), ("b".into(), Fresh::Now));
}

#[tokio::test]
async fn what_the_list_says_didnt_change_isnt_asked_again_after_a_drop() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let id = ConnectorId::made_at(1);
    let connector = Whose::Connector(id);
    bench.index.connector_tools.insert(id, "1".into());
    let shown = bench.store.shows(GetConnectorTools { connector });
    bench.will_say(json!({"tools": []}));
    assert_eq!(bench.goes_on().await, ["GetConnectorTools"]);
    let has_come = matches!(shown.now(), Shows::Here { is: Fresh::Now, .. });
    assert!(has_come);
    bench.store.is_cut_off(None);
    bench.store.is_back();
    assert!(bench.goes_on().await.is_empty());
    bench.index.connector_tools.insert(id, "2".into());
    assert_eq!(bench.goes_on().await, ["GetConnectorTools"]);
}

#[tokio::test]
async fn whats_missing_is_asked_for_at_once_and_whats_old_waits_for_the_list() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let old = bench.store.shows(file("a.rs"));
    bench.will_say(found("a"));
    bench.goes_on().await;
    bench.store.is_cut_off(None);
    bench.store.is_back();
    bench.has_the_list = false;
    let missing = bench.store.shows(file("b.rs"));
    bench.will_say(found("b"));
    assert_eq!(bench.goes_on().await.len(), 1);
    assert_eq!(here(missing.now()).0, "b");
    assert_eq!(here(old.now()).1, Fresh::Coming);
    bench.has_the_list = true;
    bench.will_say(found("a"));
    assert_eq!(bench.goes_on().await.len(), 1);
    assert_eq!(here(old.now()).1, Fresh::Now);
}

#[tokio::test]
async fn going_from_one_place_to_another_keeps_the_last_until_the_next_is_there() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let mut shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("a"));
    bench.goes_on().await;
    shown.turns_to(file("b.rs"));
    let before = Shows::Before {
        answer: Arc::new("a".to_owned()),
        is_slow: false,
    };
    assert_eq!(shown.now(), before);
    bench.will_say(found("b"));
    bench.goes_on().await;
    assert_eq!(here(shown.now()).0, "b");
    shown.turns_to(file("a.rs"));
    assert_eq!(
        here(shown.now()),
        ("a".into(), Fresh::Coming),
        "it's here still"
    );
}

fn guide() -> GetProjectGuide {
    let project = ProjectId::made_at(1);
    GetProjectGuide { project }
}

fn read(sum: &str) -> Value {
    json!(ProjectGuide {
        sum: sum.to_owned(),
        ..ProjectGuide::default()
    })
}

#[tokio::test]
async fn a_refusal_keeps_what_was_there_and_says_why() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(guide());
    bench.will_say(read("1"));
    bench.goes_on().await;
    shown.asks_again();
    bench.will_refuse();
    bench.goes_on().await;
    let (answer, is) = here(shown.now());
    assert_eq!(answer.sum, "1");
    assert!(matches!(is, Fresh::Failed(why) if why.contains("no")));
}

fn offers(ids: &[&str]) -> Value {
    let offer = |id: &&str| json!({"id": id});
    json!({"offers": ids.iter().map(offer).collect::<Vec<_>>()})
}

#[tokio::test]
async fn a_part_shows_until_the_rest_is_there() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(OffersFor(For::Every));
    let many = |all: Offers| all.offers.len();
    bench.will_say(offers(&["linear"]));
    assert_eq!(bench.goes_on().await, ["GetOffers", "GetOffers"]);
    assert_eq!(many(here(shown.now()).0), 1, "what came stays");
    bench.will_say(offers(&["linear"]));
    bench.will_say(offers(&["linear", "sentry"]));
    bench.goes_on().await;
    let (all, is) = here(shown.now());
    assert_eq!((many(all), is), (2, Fresh::Now));

    shown.asks_again();
    bench.will_say(offers(&["linear"]));
    bench.goes_on().await;
    let all = here(shown.now()).0;
    assert_eq!(many(all), 2, "a part never takes the place of all of it");
}

#[tokio::test]
async fn a_list_grows_without_shrinking_first_and_asks_again_once_more_was_shown() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let page = |titles: &[&str], next: Option<At>| {
        let thing = |title: &&str| Thing {
            at: At { seq: 1, index: 0 },
            at_ms: 1,
            kind: Kind::Page,
            title: Some((*title).to_owned()),
            url: None,
            used: None,
        };
        json!(ThingPage {
            items: titles.iter().map(thing).collect(),
            total: 2,
            next,
        })
    };
    let more = Some(At { seq: 1, index: 0 });
    let things = |at_least| ThingsIn {
        thread: thread(),
        words: String::new(),
        at_least,
    };
    let mut shown = bench.store.shows(things(1));
    bench.will_say(page(&["b"], more));
    assert_eq!(bench.goes_on().await, ["ListThings"]);
    shown.turns_to(things(2));
    assert_eq!(here(shown.now()).0.items.len(), 1, "what's here stays");
    bench.will_say(page(&["a"], None));
    assert_eq!(bench.goes_on().await, ["ListThings"], "only what's missing");
    assert_eq!(here(shown.now()).0.items.len(), 2);
    assert!(bench.goes_on().await.is_empty());
}

#[tokio::test]
async fn an_answer_to_the_connection_before_changes_nothing() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("old"));
    let first = bench.next();
    for asked in first.asks {
        asked.await;
    }
    bench.store.is_cut_off(None);
    bench.store.is_back();
    bench.hears();
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
    bench.will_say(found("new"));
    bench.goes_on().await;
    assert_eq!(here(shown.now()).0, "new");
}

#[tokio::test]
async fn what_nobody_wants_anymore_stops_at_once() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    let next = bench.next();
    drop(shown);
    for asked in next.asks {
        meh_testing::soon(asked).await;
    }
    let came = std::iter::from_fn(|| bench.told.try_recv().ok());
    let came = came.filter(|told| matches!(told, Told::Came(_)));
    assert_eq!(came.count(), 0, "it leaves room for what's shown");
}

#[tokio::test]
async fn it_says_why_once_two_tries_failed_and_a_refusal_at_once() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.goes_on().await;
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
    bench.goes_on().await;
    assert!(matches!(shown.now(), Shows::Not { .. }));
    bench.will_say(found("a"));
    bench.goes_on().await;
    assert_eq!(here(shown.now()), ("a".into(), Fresh::Now));
}

#[tokio::test]
async fn whats_shown_survives_moving_to_another_gateway() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("here"));
    bench.goes_on().await;
    bench.store.moves_to(&Cache::memory());
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
    bench.store.is_back();
    bench.will_say(found("there"));
    bench.goes_on().await;
    assert_eq!(here(shown.now()).0, "there");
}

#[tokio::test]
async fn an_answer_goes_from_the_disk_with_its_thread_also_after_a_restart() {
    let cache = Cache::memory();
    let mut before = Bench::on(&cache);
    before.store.is_back();
    let shown = before.store.shows(file("a.rs"));
    before.will_say(found("secret plans"));
    before.goes_on().await;
    drop(shown);

    let after = Bench::on(&cache);
    after.store.only(&BTreeSet::new());
    let shown = after.store.shows(file("a.rs"));
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
}

#[tokio::test]
async fn a_window_nobody_sees_asks_once_and_then_waits_until_its_drawn() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("one"));
    bench.goes_on().await;
    bench.changes("another title");
    assert!(bench.goes_on().await.is_empty(), "nothing drew it since");
    assert_eq!(here(shown.now()).0, "one");
    bench.will_say(found("two"));
    assert_eq!(bench.goes_on().await.len(), 1);
    shown.is_old();
    assert!(bench.goes_on().await.is_empty(), "its age draws nothing");
    let _ = shown.now();
    bench.will_say(found("three"));
    assert_eq!(bench.goes_on().await.len(), 1);
    assert_eq!(here(shown.now()).0, "three");
}

#[tokio::test]
async fn it_says_when_to_look_again_so_nothing_polls() {
    let bench = Bench::on(&Cache::memory());
    let now = now_ms();
    let next = |bench: &Bench| {
        bench
            .store
            .asks(&bench.index, true, Some(&bench.link), now)
            .again_ms
    };
    assert_eq!(next(&bench), None);
    let shown = bench.store.shows(guide());
    assert!(next(&bench).is_some_and(|at| at >= now + SAYS_LOADING_AFTER_MS));
    drop(shown);
    assert_eq!(next(&bench), None);
}

#[tokio::test]
async fn whats_brought_ahead_waits_for_whats_on_the_screen() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    bench.store.brings(&file("a.rs"));
    let shown = bench.store.shows(file("b.rs"));
    bench.will_say(found("b"));
    assert_eq!(bench.goes_on().await.len(), 1);
    assert_eq!(here(shown.now()).0, "b");
    bench.will_say(found("a"));
    assert_eq!(bench.goes_on().await.len(), 1);
    assert_eq!(here(bench.store.shows(file("a.rs")).now()).0, "a");
}

#[tokio::test]
async fn one_more_goes_as_soon_as_somebody_leaves_another() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let at = ["a", "b", "c", "d", "e", "f", "g"];
    let mut shown: Vec<_> = at.map(|at| bench.store.shows(file(at))).into();
    assert_eq!(bench.next().asks.len(), MOST_AT_ONCE);
    assert_eq!(bench.next().asks.len(), 0);
    bench.hears();
    let is_asked = |it: &Showing<PanelOf>| {
        let all = bench.store.all();
        all.entries[&it.held.name].asking.is_some()
    };
    let one = shown.iter().position(is_asked).unwrap();
    drop(shown.remove(one));
    let told = bench.told.try_recv();
    assert!(matches!(told, Ok(Told::Asks)), "it says that there's room");
    assert_eq!(bench.next().asks.len(), 1);
}

#[tokio::test]
async fn a_window_nobody_sees_doesnt_try_again_either() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("one"));
    bench.goes_on().await;
    let _ = shown.now();
    bench.changes("another title");
    assert_eq!(bench.goes_on().await.len(), 1, "that one fails");
    assert!(bench.goes_on().await.is_empty());
    assert_eq!(here(shown.now()), ("one".into(), Fresh::Coming));
    assert_eq!(bench.goes_on().await.len(), 1, "what failed is still old");
}

#[tokio::test]
async fn what_a_button_answered_shows_at_once_and_is_asked_for_again() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.goes_on().await;
    drop(shown.now());
    bench.goes_on().await;
    assert!(matches!(shown.now(), Shows::Not { .. }));
    bench.store.keeps(&file("a.rs"), "merged".into());
    assert_eq!(here(shown.now()), ("merged".into(), Fresh::Coming));
    bench.store.keeps(&file("b.rs"), "nobody looks".into());
    bench.will_say(found("merged, and more"));
    assert_eq!(bench.goes_on().await.len(), 1);
    assert_eq!(here(shown.now()), ("merged, and more".into(), Fresh::Now));
}

#[tokio::test]
async fn nothing_of_another_gateway_shows_while_the_next_is_awaited() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let mut shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("a"));
    bench.goes_on().await;
    shown.turns_to(file("b.rs"));
    assert!(matches!(shown.now(), Shows::Before { .. }));
    bench.store.moves_to(&Cache::memory());
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
}

#[tokio::test]
async fn a_file_that_changes_right_after_it_came_is_asked_for_without_a_wait_of_its_own() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("one"));
    bench.goes_on().await;
    let _ = shown.now();
    bench.store.is_cut_off(None);
    bench.store.is_back();
    let next = bench.next();
    assert_eq!(next.asks.len(), 1, "at once after a drop");
}

#[tokio::test]
async fn whats_missing_waits_for_somebody_to_see_it_too() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    assert_eq!(bench.goes_on().await.len(), 1, "that one fails");
    assert!(bench.goes_on().await.is_empty(), "nothing drew it since");
    drop(shown.now());
    assert_eq!(bench.goes_on().await.len(), 1);
}

#[tokio::test]
async fn whats_asked_for_when_it_drops_is_asked_for_again() {
    let bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let _shown = bench.store.shows(file("a.rs"));
    assert_eq!(bench.next().asks.len(), 1);
    bench.store.is_cut_off(None);
    bench.store.is_back();
    assert_eq!(bench.next().asks.len(), 1, "nobody drew it meanwhile");
}

#[tokio::test]
async fn a_change_ends_the_wait_after_any_failure() {
    let mut bench = Bench::on(&Cache::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    for _ in 0..3 {
        bench.goes_on().await;
        drop(shown.now());
    }
    bench.now += AT_MOST_EVERY_MS;
    assert!(bench.next().asks.is_empty(), "it was lost three times");
    bench.changes("another title");
    assert_eq!(bench.next().asks.len(), 1);
}

#[tokio::test]
async fn whats_only_partly_there_shows_and_isnt_kept() {
    #[derive(Clone)]
    struct Partly;
    impl Knowable for Partly {
        type Answer = String;
        const NAME: &'static str = "Partly";
        fn key(&self) -> String {
            String::new()
        }
        fn version(&self, _: &Index) -> Version {
            Version::newest()
        }
        fn ask(&self, _: &Index, gets: Gets<String>) -> BoxFuture<Result<String>> {
            gets.lacks_something();
            Box::pin(async { Ok("some of it".to_owned()) })
        }
    }
    let cache = Cache::memory();
    let mut bench = Bench::on(&cache);
    bench.store.is_back();
    let shown = bench.store.shows(Partly);
    bench.goes_on().await;
    assert_eq!(here(shown.now()), ("some of it".into(), Fresh::Now));
    let after = Bench::on(&cache);
    assert_eq!(after.store.shows(Partly).now().here(), None);
}

#[test]
fn whats_shown_twice_at_once_is_looked_at_once_and_then_its_quiet() {
    let (mut board, mut happened) = Board::new(Stores::memory());
    let mut settle = |board: &mut Board| {
        let mut all = 0;
        while let Ok(what) = happened.try_recv() {
            all += 1;
            board.happened(what);
        }
        all
    };
    let twice = || [file("a.rs"), file("a.rs")];
    let mut shown = Showings::default();
    shown.are(&board, twice());
    assert_eq!((settle(&mut board), shown.all().count()), (1, 1));
    shown.are(&board, twice());
    assert_eq!(settle(&mut board), 0, "nothing changed");
}
