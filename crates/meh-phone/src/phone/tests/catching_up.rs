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

    fn catching_up_after(&mut self, wait: Duration) -> Vec<Value> {
        self.bench.actor.settle_sync_at(Instant::now() + wait);
        let heard = self.bench.heard().into_iter();
        heard
            .filter(|said| said["heard"] == "catching_up")
            .map(|said| said["on"].clone())
            .collect()
    }

    fn is_answered(&self) -> bool {
        self.bench.heard().iter().any(|it| it["heard"] == "reply")
    }
}

#[test]
fn a_phone_that_wakes_is_catching_up_until_its_list_and_thread_are_current() {
    let mut opened = opened_thread();
    assert!(opened.catching_up_after(REPORT_AFTER).is_empty());
    opened.sleep();
    assert!(opened.catching_up_after(REPORT_AFTER).is_empty());

    opened.wake();
    assert_eq!(opened.gateway.threads_followed(), 2);
    assert!(opened.catching_up_after(Duration::ZERO).is_empty());
    assert_eq!(opened.catching_up_after(REPORT_AFTER), [true]);

    opened.list_arrives("Sign in again");
    assert!(opened.catching_up_after(REPORT_AFTER).is_empty());
    opened.message_arrives(2);
    assert!(opened.catching_up_after(REPORT_AFTER).is_empty());
    opened.thread_catches_up();
    assert_eq!(opened.catching_up_after(REPORT_AFTER), [false]);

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
    assert_eq!(opened.catching_up_after(REPORT_AFTER), [true]);
    opened.list_arrives("Sign in again");
    assert_eq!(opened.catching_up_after(REPORT_AFTER), [false]);
}

#[test]
fn catching_up_at_once_is_never_mentioned() {
    let mut opened = opened_thread();
    opened.sleep();
    opened.wake();
    opened.list_arrives("Sign in again");
    opened.thread_catches_up();
    assert!(opened.catching_up_after(REPORT_AFTER).is_empty());
}

#[test]
fn coming_back_before_the_phone_sleeps_keeps_what_it_follows() {
    let mut opened = opened_thread();
    let followed = opened.gateway.threads_followed();
    opened.bench.ask(json!({"ask": "in_back"}));
    opened.wake();
    assert_eq!(opened.gateway.threads_followed(), followed);
    assert!(opened.catching_up_after(REPORT_AFTER).is_empty());
}

#[test]
fn a_gateway_out_of_reach_isnt_catching_up() {
    let mut opened = opened_thread();
    opened.sleep();
    opened.wake();
    assert_eq!(opened.catching_up_after(REPORT_AFTER), [true]);
    let offline = Told::Offline("nothing answered".into());
    opened.bench.actor.told(offline);
    assert_eq!(opened.catching_up_after(REPORT_AFTER), [false]);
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
