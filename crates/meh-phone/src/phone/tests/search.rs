use super::*;
use meh_client::link::stub_gateway::Says;
use meh_link::{
    api::{Listed, Threads},
    search::{By, Hit, Results, Words},
};
use meh_proto::event::Archived;

const SEQ: u64 = 7;

fn hit(thread: ThreadId, line: &str, found: std::ops::Range<usize>) -> Hit {
    Hit {
        thread,
        best: Words {
            seq: SEQ,
            at_ms: 1,
            line: line.into(),
            found: vec![found],
            by: By::You,
        },
        more: vec![],
    }
}

fn hits(hits: Vec<Hit>, threads: Threads) -> Results {
    Results::Hits {
        worker: DeviceId::made_at(1),
        hits,
        threads,
    }
}

fn group<'a>(found: &'a Value, name: &str) -> &'a [Value] {
    let mut groups = found["groups"].as_array().expect("groups").iter();
    let group = groups.find(|group| group["name"] == name);
    group.map_or(&[], |group| group["found"].as_array().expect("rows"))
}

const SAID: &str = "In the conversation";

impl Bench {
    fn searches(&mut self, typed: &str) -> u64 {
        self.ask(json!({"ask": "jump", "typed": typed}));
        self.actor.search.generation()
    }

    fn finds(&mut self, generation: u64, results: Result<Results, ClientError>) {
        self.actor
            .finished(Done::FoundMessages(generation, results));
    }

    fn found(&self) -> Option<Value> {
        let mut heard = self.heard().into_iter();
        heard.rfind(|said| said["heard"] == "found")
    }

    fn titled(&mut self, at: u64, title: &str) -> (ThreadId, Listed) {
        let thread = self.thread(None);
        let index = &mut self.actor.board.index;
        let mut listed = index
            .beneath(|index| index.threads.remove(&thread))
            .expect("the thread");
        listed.summary.title = title.into();
        (ThreadId::made_at(at), listed)
    }

    fn lists(&mut self, thread: ThreadId, listed: Listed) {
        let index = &mut self.actor.board.index;
        index.beneath(|index| index.threads.insert(thread, listed));
    }

    fn page_finds(&self) -> Vec<(u64, Value)> {
        page_finds(&self.heard())
    }
}

pub(super) fn page_finds(heard: &[Value]) -> Vec<(u64, Value)> {
    let told = heard.iter().filter_map(|said| {
        let told = said["js"].as_str()?.strip_prefix("meh.hear(")?;
        serde_json::from_str::<Value>(told.strip_suffix(')')?).ok()
    });
    let finds = told.filter(|told| told["tell"] == "find");
    finds
        .map(|told| (told["seq"].as_u64().expect("a seq"), told["words"].clone()))
        .collect()
}

#[test]
fn what_was_said_comes_in_as_each_device_answers() {
    let mut bench = bench();
    let (near, its) = bench.titled(1, "Fix the login");
    bench.lists(near, its);
    let (far, old) = bench.titled(2, "Rotate keys");
    let search = bench.searches("token");
    let found = bench.found().expect("it's told at once");
    assert_eq!(found["empty"], "Searching…");

    let first = hits(vec![hit(near, "The token ran out", 4..9)], Threads::new());
    bench.finds(search, Ok(first));
    let found = bench.found().expect("it's told");
    let [row] = group(&found, SAID) else {
        panic!("one row: {found}");
    };
    assert_eq!(row["title"], "Fix the login");
    assert_eq!(row["place"]["id"], json!(near));
    let said = json!({
        "seq": SEQ, "words": ["token"], "icon": null,
        "parts": [
            {"text": "You: ", "is_found": false}, {"text": "The ", "is_found": false},
            {"text": "token", "is_found": true}, {"text": " ran out", "is_found": false},
        ],
    });
    assert_eq!(row["message"], said);
    assert_eq!(found["empty"], Value::Null);

    let second = hits(vec![hit(far, "token", 0..5)], [(far, old)].into());
    bench.finds(search, Ok(second));
    bench.finds(search, Ok(Results::Done));
    let found = bench.found().expect("it's told");
    assert_eq!(group(&found, SAID).len(), 2, "also one that isn't listed");
}

#[test]
fn an_answer_to_an_older_search_is_dropped() {
    let mut bench = bench();
    let (thread, listed) = bench.titled(1, "Fix the login");
    bench.lists(thread, listed);
    let late = || Ok(hits(vec![hit(thread, "token", 0..5)], Threads::new()));
    let older = bench.searches("tok");
    let same_words = bench.searches("token");
    let now = bench.searches("token");
    bench.found();
    for stale in [older, same_words] {
        bench.finds(stale, late());
        bench
            .actor
            .finished(Done::FoundTitles(stale, Err(ClientError::Lost)));
        assert_eq!(bench.found(), None);
    }
    bench.finds(now, late());
    assert!(bench.found().is_some());

    bench.searches("  ");
    assert_eq!(bench.found(), None, "an empty field shows the sidebar");
    bench.finds(now, late());
    assert_eq!(bench.found(), None);

    let before = bench.searches("token");
    bench.actor.finished(Done::Forgot(None));
    bench.found();
    bench.finds(before, late());
    assert_eq!(bench.found(), None, "it was another gateway's");
}

#[test]
fn a_new_search_stops_asking_for_the_older_one() {
    let mut bench = bench();
    let says = Arc::new(Says::default());
    says.holds("SearchTitles");
    says.holds("SearchThreads");
    let runtime = bench.actor.runtime.clone();
    let within = runtime.enter();
    bench.actor.news = None;
    bench.actor.board.connects(says.link());
    bench.searches("tok");
    let older = bench.actor.search.requests();
    assert_eq!(older.len(), 2, "titles, and what was said");
    let mut asked = 0;
    let mut titles = async || {
        let names = says.asked().into_iter();
        asked += names.filter(|name| *name == "SearchTitles").count();
        (asked, says.waiting_for("SearchTitles"))
    };
    runtime.block_on(meh_testing::until(&mut titles, |seen| *seen == (1, 1)));
    bench.searches("token");
    runtime.block_on(meh_testing::until(&mut titles, |seen| *seen == (2, 1)));
    runtime.block_on(meh_testing::until(
        async || older.iter().all(tokio::task::AbortHandle::is_finished),
        |stopped| *stopped,
    ));
    says.will_say_to("SearchTitles", Err(ClientError::Lost));
    let next = runtime.block_on(meh_testing::soon(bench.done.recv()));
    let now = bench.actor.search.generation();
    assert!(
        matches!(next, Some(Done::FoundTitles(generation, _)) if generation == now),
        "the older one no longer waits for an answer"
    );
    let now = &bench.actor.search.requests()[1..];
    assert!(now.iter().all(|request| !request.is_finished()));
    bench.searches("t");
    assert_eq!(bench.actor.search.requests().len(), 1, "titles alone");
    drop(within);
}

#[test]
fn a_thread_found_by_its_title_isnt_listed_again_for_its_words() {
    let mut bench = bench();
    let (open, listed) = bench.titled(1, "Renew the token");
    bench.lists(open, listed);
    let (archived, mut old) = bench.titled(2, "Old token");
    old.summary.archived = Some(Archived::ByHand);
    let (other, listed) = bench.titled(3, "Fix the login");
    bench.lists(other, listed);

    let search = bench.searches("token");
    let all = [open, archived, other].map(|thread| hit(thread, "token", 0..5));
    let threads: Threads = [(archived, old)].into();
    bench.finds(search, Ok(hits(all.to_vec(), threads.clone())));
    let titles = Ok(ThreadsFound { threads });
    bench.actor.finished(Done::FoundTitles(search, titles));
    bench.finds(search, Ok(Results::Done));

    let found = bench.found().expect("it's told");
    let threads = |name| -> Vec<_> {
        let rows = group(&found, name).iter();
        rows.map(|row| row["place"]["id"].clone()).collect()
    };
    let mut named = threads("Threads");
    named.sort_by_key(ToString::to_string);
    assert_eq!(named, [json!(open), json!(archived)]);
    assert_eq!(threads(SAID), [json!(other)]);
}

#[test]
fn it_says_what_it_couldnt_search() {
    let mut bench = bench();
    bench.can_start();
    let worker = bench.gateway();
    let search = bench.searches("zzz");
    bench.finds(search, Ok(Results::NoAnswer { worker }));
    bench.finds(search, Ok(Results::Done));
    let found = bench.found().expect("it's told");
    assert_eq!(found["note"], "Not searched: atlas");
    assert_eq!(found["empty"], Value::Null);

    let search = bench.searches("zzz");
    bench.finds(search, Ok(Results::Done));
    let found = bench.found().expect("it's told");
    assert_eq!(found["note"], Value::Null);
    assert_eq!(found["empty"], "No matches.");

    let search = bench.searches("zzz");
    bench.finds(search, Err(ClientError::Lost));
    let found = bench.found().expect("it's told");
    assert_eq!(found["note"], "Can't reach atlas.");

    bench.searches("in:nowhere zzz");
    let found = bench.found().expect("it's told");
    assert_eq!(found["note"], "No project called nowhere");
}

#[test]
fn a_message_in_a_thread_that_isnt_open_yet_is_found_once_it_is() {
    let mut bench = bench();
    let shown = bench.thread(None);
    bench.show(shown);
    let (wanted, listed) = bench.titled(1, "Fix the login");
    bench.lists(wanted, listed);
    bench.heard();
    let jump = json!({"ask": "jump_to", "thread": wanted, "seq": SEQ, "words": ["token"]});
    let here = json!({"ask": "jump_to", "thread": shown, "seq": 1, "words": []});
    bench.ask(here);
    assert_eq!(bench.page_finds(), [(1, json!([]))]);

    bench.ask(json!({"ask": "chose", "thread": wanted}));
    bench.ask(jump.clone());
    assert_eq!(bench.page_finds(), []);
    bench.ask(json!({"ask": "open", "thread": wanted}));
    assert!(bench.actor.pending_jump.is_none());
    assert_eq!(bench.actor.page.thread(), Some(wanted));

    for leaves in [
        json!({"ask": "open", "thread": shown}),
        json!({"ask": "chose", "thread": shown}),
        json!({"ask": "close"}),
    ] {
        bench.ask(json!({"ask": "close"}));
        bench.ask(jump.clone());
        assert!(bench.actor.pending_jump.is_some());
        bench.ask(leaves.clone());
        assert!(bench.actor.pending_jump.is_none(), "{leaves}");
    }
}

#[test]
fn a_hit_from_the_gateway_opens_at_its_message() {
    let mut its = spaces::visit();
    its.ask(json!({"ask": "jump", "typed": "the"}));
    let found = its.until(|said| {
        said["heard"] == "found"
            && group(said, SAID)
                .iter()
                .any(|row| row["message"]["seq"] != 1)
    });
    let mut rows = group(&found, SAID).iter();
    let row = rows.find(|row| row["message"]["seq"] != 1).expect("a hit");
    let (thread, said) = (&row["place"]["id"], &row["message"]);
    its.ask(json!({
        "ask": "jump_to", "thread": thread, "seq": said["seq"], "words": said["words"],
    }));
    its.ask(json!({"ask": "open", "thread": thread}));
    let (seq, words) = its.page_finds();
    assert_eq!((json!(seq), &words), (said["seq"].clone(), &said["words"]));
}
