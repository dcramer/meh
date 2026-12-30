use super::*;
use crate::sync_status::{REFRESH_TIMEOUT, REPORT_AFTER};
use meh_client::link::stub_gateway::Says;
use meh_link::api::ThreadNews;

struct Opened {
    bench: Bench,
    thread: ThreadId,
    gateway: Arc<Says>,
}

fn opened_thread() -> Opened {
    let mut bench = bench();
    let thread = bench.thread(None);
    let gateway = Arc::<Says>::default();
    let link = {
        let _guard = bench._runtime.enter();
        gateway.link()
    };
    bench.actor.board.link = Some(link);
    bench.show(thread);
    bench.ask(json!({"ask": "in_front"}));
    let mut opened = Opened {
        bench,
        thread,
        gateway,
    };
    opened.thread_catches_up();
    opened.bench.heard();
    opened
}

impl Opened {
    fn sleep(&mut self) {
        self.bench.ask(json!({"ask": "in_back"}));
        self.bench.ask(json!({"ask": "falls_asleep"}));
    }

    fn wake(&mut self) {
        self.bench.ask(json!({"ask": "in_front"}));
    }

    fn list_arrives(&mut self, title: &str) {
        let mut index = Index::clone(&self.bench.actor.board.index);
        let listed = index.threads.get_mut(&self.thread).expect("it's listed");
        listed.summary.title = title.into();
        let index = Box::new(index);
        self.bench.actor.told(Told::News(News::All { index }));
        self.bench.actor.settle();
    }

    fn message_arrives(&mut self, seq: u64) {
        let event = serde_json::from_value(json!({
            "seq": seq, "at_ms": seq, "kind": "user_message", "id": MessageId::made_at(seq),
            "content": [], "device": DeviceId::made_at(77),
        }));
        let event = event.expect("an event");
        self.gateway.tells_the_thread(ThreadNews::Event { event });
        self.bench.page_comes();
        self.bench.actor.settle();
    }

    fn thread_catches_up(&mut self) {
        self.gateway.tells_the_thread(ThreadNews::CaughtUp);
        self.bench.page_comes();
        self.bench.actor.settle();
    }

    fn notes_after(&mut self, wait: Duration) -> Vec<Value> {
        self.bench.actor.settle_sync_at(Instant::now() + wait);
        let heard = self.bench.heard().into_iter();
        heard
            .filter(|said| said["heard"] == "sync_note")
            .map(|said| said["words"].clone())
            .collect()
    }

    fn is_answered(&self) -> bool {
        self.bench.heard().iter().any(|it| it["heard"] == "reply")
    }
}

#[test]
fn a_phone_that_wakes_is_catching_up_until_its_list_and_thread_are_current() {
    let mut opened = opened_thread();
    assert!(opened.notes_after(REPORT_AFTER).is_empty());
    opened.sleep();
    assert!(opened.notes_after(REPORT_AFTER).is_empty());

    opened.wake();
    assert_eq!(opened.gateway.threads_followed(), 2);
    assert!(opened.notes_after(Duration::ZERO).is_empty());
    assert_eq!(opened.notes_after(REPORT_AFTER), ["Updating"]);

    opened.list_arrives("Sign in again");
    assert!(opened.notes_after(REPORT_AFTER).is_empty());
    opened.message_arrives(2);
    assert!(opened.notes_after(REPORT_AFTER).is_empty());
    opened.thread_catches_up();
    assert_eq!(opened.notes_after(REPORT_AFTER), [Value::Null]);

    let actor = &opened.bench.actor;
    let title = &actor.board.index.threads[&opened.thread].summary.title;
    assert_eq!(title, "Sign in again");
    assert_eq!(actor.page.shown_seq(), Some(2));
}

#[test]
fn a_thread_that_catches_up_first_still_waits_for_the_list() {
    let mut opened = opened_thread();
    opened.sleep();
    opened.wake();
    opened.thread_catches_up();
    assert_eq!(opened.notes_after(REPORT_AFTER), ["Updating"]);
    opened.list_arrives("Sign in again");
    assert_eq!(opened.notes_after(REPORT_AFTER), [Value::Null]);
}

#[test]
fn catching_up_at_once_is_never_mentioned() {
    let mut opened = opened_thread();
    opened.sleep();
    opened.wake();
    opened.list_arrives("Sign in again");
    opened.thread_catches_up();
    assert!(opened.notes_after(REPORT_AFTER).is_empty());
}

#[test]
fn coming_back_before_the_phone_sleeps_keeps_what_it_follows() {
    let mut opened = opened_thread();
    let followed = opened.gateway.threads_followed();
    opened.bench.ask(json!({"ask": "in_back"}));
    opened.wake();
    assert_eq!(opened.gateway.threads_followed(), followed);
    assert!(opened.notes_after(REPORT_AFTER).is_empty());
}

#[test]
fn a_gateway_out_of_reach_says_how_old_the_copy_is() {
    let mut opened = opened_thread();
    opened.sleep();
    opened.wake();
    assert_eq!(opened.notes_after(REPORT_AFTER), ["Updating"]);
    let offline = Told::Offline("nothing answered".into());
    opened.bench.actor.told(offline);
    let notes = opened.notes_after(REPORT_AFTER);
    assert!(
        notes[0].as_str().unwrap().starts_with("As of "),
        "{notes:?}"
    );
    opened.bench.actor.told(Told::Reached);
    assert!(opened.notes_after(Duration::ZERO).is_empty());
    assert_eq!(opened.notes_after(REPORT_AFTER), ["Updating"]);
}

#[test]
fn a_gateway_thats_back_and_current_at_once_never_says_updating() {
    let mut opened = opened_thread();
    opened.sleep();
    opened.wake();
    let offline = Told::Offline("nothing answered".into());
    opened.bench.actor.told(offline);
    assert_eq!(opened.notes_after(Duration::ZERO).len(), 1);
    opened.bench.actor.told(Told::Reached);
    assert!(opened.notes_after(Duration::ZERO).is_empty());
    opened.thread_catches_up();
    opened.bench.heard();
    opened.list_arrives("Sign in again");
    assert_eq!(opened.notes_after(Duration::ZERO), [Value::Null]);
    let actor = &mut opened.bench.actor;
    assert!(actor.sync.next_change_in(Instant::now()).is_none());
}

#[test]
fn what_a_phone_kept_is_as_old_as_when_it_fell_asleep() {
    let mut opened = opened_thread();
    opened.sleep();
    let asleep = now_ms();
    let clock_goes_on = meh_testing::until(async || now_ms(), |now| *now > asleep);
    opened.bench._runtime.block_on(clock_goes_on);
    opened.wake();
    let offline = Told::Offline("nothing answered".into());
    opened.bench.actor.told(offline);
    let since = opened.bench.actor.board.cut_off_since_ms();
    let since = since.expect("it's cut off");
    assert!(since <= asleep, "{since} is after {asleep}");
}

#[test]
fn pulling_the_conversation_refreshes_until_its_page_hears_its_over() {
    let mut opened = opened_thread();
    let followed = opened.gateway.threads_followed();
    let token = opened.bench.token.clone();
    let said = json!({"call": "refresh", "token": token});
    opened.bench.ask(json!({"ask": "page_said", "said": said}));
    assert_eq!(opened.gateway.threads_followed(), followed + 1);
    opened.thread_catches_up();
    opened.bench.heard();
    opened.list_arrives("Sign in again");
    opened.bench.last_told("refreshed");
}

#[test]
fn a_refresh_is_answered_once_everything_is_current() {
    let mut opened = opened_thread();
    let followed = opened.gateway.threads_followed();
    opened.bench.ask(json!({"ask": "refresh"}));
    assert_eq!(opened.gateway.threads_followed(), followed + 1);
    opened.list_arrives("Sign in again");
    assert!(!opened.is_answered());
    opened.thread_catches_up();
    assert!(opened.is_answered());
}

#[test]
fn a_refresh_ends_when_the_gateway_is_out_of_reach_or_too_slow() {
    let mut opened = opened_thread();
    opened.bench.ask(json!({"ask": "refresh"}));
    opened.bench.actor.settle_sync_at(Instant::now());
    assert!(!opened.is_answered());
    let late = Instant::now() + REFRESH_TIMEOUT;
    opened.bench.actor.settle_sync_at(late);
    assert!(opened.is_answered());

    opened.bench.ask(json!({"ask": "refresh"}));
    let offline = Told::Offline("nothing answered".into());
    opened.bench.actor.told(offline);
    opened.bench.actor.settle();
    assert!(opened.is_answered());
}

#[test]
fn news_from_before_a_refresh_doesnt_end_it() {
    let mut opened = opened_thread();
    opened.gateway.tells_the_thread(ThreadNews::CaughtUp);
    let superseded = meh_testing::soon(opened.bench.came.recv());
    let superseded = opened.bench._runtime.block_on(superseded);
    opened.bench.ask(json!({"ask": "refresh"}));
    opened.list_arrives("Sign in again");
    let actor = &mut opened.bench.actor;
    actor.page.came(superseded.expect("it runs"), &actor.board);
    actor.settle();
    assert!(!opened.is_answered());
    opened.thread_catches_up();
    assert!(opened.is_answered());
}
