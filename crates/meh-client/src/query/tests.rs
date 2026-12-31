use super::*;
use crate::{
    client_state::Stores, connectors::OffersFor, link::stub_gateway::Says, sidebar::tests::summary,
    thread_artifacts::ThreadArtifacts, usage::EachDayKept,
};
use meh_link::{
    api::{
        ErrorCode, Listed,
        connectors::Offers,
        project_guide::{GetProjectGuide, ProjectGuide},
        threads::{LookInFolder, ThingPage},
        tools::GetConnectorTools,
        usage::UsageKept,
    },
    shared::{ProjectScope, ToolOwner},
};
use meh_proto::{
    folder::{Found, Look},
    id::{ConnectorId, DeviceId, ProjectId},
    shown_item::{Kind, ShownItem, ShownItemRef},
};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const NOW: u64 = 1_797_300_000_000;

fn thread() -> ThreadId {
    "00000000000000000000000001".parse().unwrap()
}

struct Bench {
    store: Queries,
    link: Link,
    says: Arc<Says>,
    index: Index,
    has_the_list: bool,
    told: UnboundedReceiver<Told>,
    now: u64,
}

impl Bench {
    fn on(local: &LocalStore) -> Self {
        let says = Arc::<Says>::default();
        let link = says.link();
        let (tells, told) = unbounded_channel();
        Self {
            store: Queries::on(local.clone(), move |it| drop(tells.send(it))),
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
        self.says.will_say(Ok(answer));
    }

    fn asked(&self) -> Vec<&'static str> {
        self.says.asked()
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
        self.says.will_say(Err(refused));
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

impl Query for PanelOf {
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
    let local = LocalStore::memory();
    let mut before = Bench::on(&local);
    before.store.is_back();
    let shown = before.store.shows(file("a.rs"));
    assert_eq!(shown.now(), Shows::NotYet { is_slow: false });
    before.will_say(found("one"));
    before.goes_on().await;
    assert_eq!(here(shown.now()), ("one".into(), Fresh::Now));

    let mut after = Bench::on(&local);
    let shown = after.store.shows(file("a.rs"));
    assert_eq!(here(shown.now()), ("one".into(), Fresh::Coming));
    after.store.is_cut_off(Some("Can't reach atlas.".into()));
    assert!(matches!(here(shown.now()).1, Fresh::AsOf(_)));
    let never = after.store.shows(file("b.rs"));
    assert!(
        matches!(never.now(), Shows::Not { .. }),
        "it never says it's empty"
    );

    after.store.is_back();
    after.will_say(found("b"));
    after.will_say(found("two"));
    after.goes_on().await;
    assert_eq!(here(shown.now()), ("two".into(), Fresh::Now));
    assert_eq!(here(never.now()), ("b".into(), Fresh::Now));
}

#[tokio::test]
async fn what_the_list_says_didnt_change_isnt_asked_again_after_a_drop() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let id = ConnectorId::made_at(1);
    let connector = ToolOwner::Connector(id);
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
async fn usage_refreshes_the_same_day_when_the_gateways_usage_changes() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(EachDayKept);
    let answer = || serde_json::to_value(UsageKept::default()).unwrap();
    bench.will_say(answer());
    assert_eq!(bench.goes_on().await, ["GetUsage"]);
    assert!(matches!(shown.now(), Shows::Here { .. }));

    bench.index.knows_chats = true;
    assert!(
        bench.goes_on().await.is_empty(),
        "unrelated index fields don't refetch"
    );

    bench.index.usage_version = 1;
    bench.will_say(answer());
    assert_eq!(bench.goes_on().await, ["GetUsage"]);
}

#[tokio::test]
async fn usage_version_changes_activity_and_thread_usage_versions() {
    let mut bench = Bench::on(&LocalStore::memory());
    let asked = crate::activity::Asked::default();
    let thread_usage = meh_link::api::usage::GetThreadUsage { thread: thread() };
    let activity = crate::query::Query::version(&asked, &bench.index);
    let usage = crate::query::Query::version(&thread_usage, &bench.index);
    bench.index.usage_version = 1;
    assert_ne!(crate::query::Query::version(&asked, &bench.index), activity);
    assert_ne!(
        crate::query::Query::version(&thread_usage, &bench.index),
        usage
    );
}

#[tokio::test]
async fn whats_missing_is_asked_for_at_once_and_whats_old_waits_for_the_list() {
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(OffersFor(ProjectScope::default()));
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
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let page = |titles: &[&str], next: Option<ShownItemRef>| {
        let thing = |title: &&str| ShownItem {
            at: ShownItemRef { seq: 1, index: 0 },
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
    let more = Some(ShownItemRef { seq: 1, index: 0 });
    let things = |at_least| ThreadArtifacts {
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
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("here"));
    bench.goes_on().await;
    bench.store.moves_to(LocalStore::memory());
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
    bench.store.is_back();
    bench.will_say(found("there"));
    bench.goes_on().await;
    assert_eq!(here(shown.now()).0, "there");
}

#[tokio::test]
async fn an_answer_goes_from_the_disk_with_its_thread_also_after_a_restart() {
    let local = LocalStore::memory();
    let mut before = Bench::on(&local);
    before.store.is_back();
    let shown = before.store.shows(file("a.rs"));
    before.will_say(found("secret plans"));
    before.goes_on().await;
    drop(shown);

    let after = Bench::on(&local);
    after.store.only(&BTreeSet::new());
    local.threads_are(BTreeSet::new());
    let shown = after.store.shows(file("a.rs"));
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
}

#[tokio::test]
async fn a_window_nobody_sees_asks_once_and_then_waits_until_its_drawn() {
    let mut bench = Bench::on(&LocalStore::memory());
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
    let bench = Bench::on(&LocalStore::memory());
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
async fn it_draws_once_when_it_turns_slow_and_not_for_each_look() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.now = now_ms();
    let shown = bench.store.shows(guide());
    bench.next();
    assert!(!bench.next().shows_more, "it isn't slow yet");
    bench.now += SAYS_LOADING_AFTER_MS + 1_000;
    assert!(bench.next().shows_more);
    assert!(!bench.next().shows_more, "it said so already");
    drop(shown);
}

#[tokio::test]
async fn whats_shown_draws_again_only_for_another_version() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("one"));
    bench.goes_on().await;
    drop(shown.now());
    bench.now += AT_MOST_EVERY_MS;
    assert!(!bench.next().shows_more, "it's still right");
    bench.changes("another title");
    bench.now += AT_MOST_EVERY_MS;
    assert!(bench.next().shows_more);
    assert_eq!(here(shown.now()), ("one".into(), Fresh::Coming));
}

#[tokio::test]
async fn bringing_whats_there_or_asked_for_wakes_nothing() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    bench.store.brings(&file("a.rs"));
    assert!(matches!(bench.told.try_recv(), Ok(Told::Asks)));
    bench.will_say(found("a"));
    let next = bench.next();
    bench.store.brings(&file("a.rs"));
    assert!(bench.told.try_recv().is_err(), "it's asked for");
    for asked in next.asks {
        asked.await;
    }
    bench.hears();
    bench.store.brings(&file("a.rs"));
    assert!(bench.told.try_recv().is_err(), "it's there");
}

#[tokio::test]
async fn whats_brought_ahead_waits_for_whats_on_the_screen() {
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let at = ["a", "b", "c", "d", "e", "f", "g"];
    let mut shown: Vec<_> = at.map(|at| bench.store.shows(file(at))).into();
    assert_eq!(bench.next().asks.len(), MOST_AT_ONCE);
    assert_eq!(bench.next().asks.len(), 0);
    bench.hears();
    let is_asked = |it: &LiveQuery<PanelOf>| {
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
    let mut bench = Bench::on(&LocalStore::memory());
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
async fn what_a_button_answered_shows_at_once_and_is_right() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    bench.goes_on().await;
    drop(shown.now());
    let before = bench.next();
    let merged = "merged".to_owned();
    bench
        .store
        .shows_now(&file("a.rs"), merged, Who::CantSay, &bench.index);
    for asked in before.asks {
        meh_testing::soon(asked).await;
    }
    bench.hears();
    bench.asked();
    assert!(bench.goes_on().await.is_empty());
    assert_eq!(here(shown.now()), ("merged".into(), Fresh::Now));
}

#[tokio::test]
async fn nothing_of_another_gateway_shows_while_the_next_is_awaited() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let mut shown = bench.store.shows(file("a.rs"));
    bench.will_say(found("a"));
    bench.goes_on().await;
    shown.turns_to(file("b.rs"));
    assert!(matches!(shown.now(), Shows::Before { .. }));
    bench.store.moves_to(LocalStore::memory());
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
}

#[tokio::test]
async fn a_file_that_changes_right_after_it_came_is_asked_for_without_a_wait_of_its_own() {
    let mut bench = Bench::on(&LocalStore::memory());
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
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(file("a.rs"));
    assert_eq!(bench.goes_on().await.len(), 1, "that one fails");
    assert!(bench.goes_on().await.is_empty(), "nothing drew it since");
    drop(shown.now());
    assert_eq!(bench.goes_on().await.len(), 1);
}

#[tokio::test]
async fn whats_asked_for_when_it_drops_is_asked_for_again() {
    let bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let _shown = bench.store.shows(file("a.rs"));
    assert_eq!(bench.next().asks.len(), 1);
    bench.store.is_cut_off(None);
    bench.store.is_back();
    assert_eq!(bench.next().asks.len(), 1, "nobody drew it meanwhile");
}

#[tokio::test]
async fn a_change_ends_the_wait_after_any_failure() {
    let mut bench = Bench::on(&LocalStore::memory());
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
    impl Query for Partly {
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
    let local = LocalStore::memory();
    let mut bench = Bench::on(&local);
    bench.store.is_back();
    let shown = bench.store.shows(Partly);
    bench.goes_on().await;
    assert_eq!(here(shown.now()), ("some of it".into(), Fresh::Now));
    let after = Bench::on(&local);
    assert_eq!(after.store.shows(Partly).now().here(), None);
}

#[test]
fn whats_shown_twice_at_once_is_looked_at_once_and_then_its_quiet() {
    let (mut board, mut happened) = ClientState::new(Stores::memory());
    let mut settle = |board: &mut ClientState| {
        let mut all = 0;
        while let Ok(what) = happened.try_recv() {
            all += 1;
            board.happened(what);
        }
        all
    };
    let twice = || [file("a.rs"), file("a.rs")];
    let mut shown = LiveQueries::default();
    shown.are(&board, twice());
    assert_eq!((settle(&mut board), shown.all().count()), (1, 1));
    shown.are(&board, twice());
    assert_eq!(settle(&mut board), 0, "nothing changed");
}

#[derive(Clone, PartialEq)]
struct Passing;

impl Query for Passing {
    type Answer = String;

    const NAME: &'static str = "Passing";

    const IS_KEPT: bool = false;

    fn key(&self) -> String {
        String::new()
    }

    fn version(&self, _: &Index) -> Version {
        Version::newest()
    }

    fn ask(&self, _: &Index, gets: Gets<String>) -> BoxFuture<Result<String>> {
        Box::pin(async move {
            gets.so_far("a part".into());
            let look = Look::Read { path: "a".into() };
            let thread = thread();
            gets.ask(LookInFolder { thread, look }).await?;
            Ok("all of it".into())
        })
    }
}

#[tokio::test]
async fn whats_never_kept_is_gone_once_nobody_looks() {
    let local = LocalStore::memory();
    let mut bench = Bench::on(&local);
    bench.store.is_back();
    let shown = bench.store.shows(Passing);
    bench.will_say(found("a"));
    bench.goes_on().await;
    assert_eq!(here(shown.now()), ("all of it".into(), Fresh::Now));
    let twice = bench.store.shows(Passing);
    drop(shown);
    assert_eq!(twice.now().here().unwrap().as_str(), "all of it");
    drop(twice);
    assert_eq!(bench.store.shows(Passing).now().here(), None);
    let after = Bench::on(&local);
    assert_eq!(after.store.shows(Passing).now().here(), None);
}

#[tokio::test]
async fn a_part_doesnt_hide_that_the_rest_fails_each_time() {
    let mut bench = Bench::on(&LocalStore::memory());
    bench.store.is_back();
    let shown = bench.store.shows(Passing);
    bench.goes_on().await;
    assert_eq!(shown.now().why_not(), None);
    bench.goes_on().await;
    let (part, is) = here(shown.now());
    assert_eq!(part, "a part");
    assert!(matches!(is, Fresh::Failed(_)), "{is:?}");
}

#[tokio::test]
async fn cached_returns_retained_answer_without_live_query_and_clears_on_move() {
    let local = LocalStore::memory();
    let mut bench = Bench::on(&local);
    bench.store.is_back();
    let query = file("a.rs");
    let shown = bench.store.shows(query.clone());
    bench.will_say(found("a.rs"));
    bench.goes_on().await;
    assert!(shown.now().here().is_some());
    drop(shown);

    assert!(bench.store.cached(&query).is_some());
    bench.store.moves_to(LocalStore::memory());
    assert!(bench.store.cached(&query).is_none());
}

#[test]
fn cached_notifications_use_the_rooms_in_the_recalled_index() {
    use meh_link::api::notifications::{ListNotifications, NotificationPage};
    let mut bench = crate::sidebar::tests::Bench::new();
    let chat = bench.chats_in(None);
    let thread = bench.chat(chat, "Trip");
    bench.index.chats_to_projects();
    let local = LocalStore::memory();
    let asked = ListNotifications::default();
    let old = NotificationPage {
        not_on_the_list: bench.index.threads,
        ..Default::default()
    };
    let written = Written {
        app: "old".into(),
        at_ms: NOW,
        version: Version::newest(),
        answer: old,
    };
    let packed = pack_json(&serde_json::to_vec(&written).unwrap()).unwrap();
    keep(&local, &name_of(&asked), None, packed);
    let early = Queries::on(local.clone(), |_| {});
    let shown = early.shows(asked.clone());
    let old = shown.now();
    assert_eq!(
        old.here().unwrap().not_on_the_list[&thread].target,
        chat.as_project().into()
    );
    early.chats([chat].into());
    assert_eq!(
        shown.now().here().unwrap().not_on_the_list[&thread].target,
        chat.into()
    );
    let queries = Queries::on(local, |_| {});
    queries.chats([chat].into());
    let shown = queries.shows(ListNotifications {
        knows_chats: true,
        ..asked
    });
    let page = shown.now();
    assert_eq!(
        page.here().unwrap().not_on_the_list[&thread].target,
        chat.into()
    );
}

#[tokio::test]
async fn a_chat_announced_between_receiving_and_showing_a_reply_is_resolved() {
    use meh_link::api::notifications::ListNotifications;
    let mut bench = Bench::on(&LocalStore::memory());
    bench.changes("Plan a trip");
    let chat = ChatId::from_project(bench.index.threads[&thread()].target.project().unwrap());
    let shown = bench.store.shows(ListNotifications::default());
    bench.store.is_back();
    bench.will_say(json!({"items": [],"not_on_the_list":bench.index.threads}));
    for asked in bench.next().asks {
        asked.await;
    }
    bench.store.chats([chat].into());
    bench.hears();
    assert_eq!(
        here(shown.now()).0.not_on_the_list[&thread()].target,
        chat.into()
    );
}
